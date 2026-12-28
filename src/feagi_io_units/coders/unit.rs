//! The coder of a whole unit: which layouts it needs, made from a request that was checked
//! against the table. So a unit can't be combined with columns that don't fit its areas.

use core::num::NonZeroU16;

use super::boolean::BooleanLayout;
use super::gaze::{is_plane, GazeLayout};
use super::grid::GridLayout;
use super::midi::{MidiControl, MidiLayout};
use super::percentage::{columns_of, PercentageLayout};
use super::picture::{Colours, PictureLayout, PictureShape};
use super::pointer::{PointerForm, PointerKind, PointerLayout};
use super::pose::PoseLayout;
use super::servo::ServoLayout;
use super::sliders::{self, SlidersLayout};
use super::spectrum::SpectrumLayout;
use super::text::TextLayout;
use super::CoderError;
use crate::feagi_io_units::coding::{AreaCoding, Frames, ValueCount};
use crate::feagi_io_units::definition::{CoderRule, UnitDefinition};
use crate::feagi_io_units::request::{CheckedUnit, MAX_AREAS};

/// The coder of one area that is read or written on its own.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum AreaCoder {
    Boolean(BooleanLayout),
    Percentage(PercentageLayout),
    Picture(PictureLayout),
    Grid(GridLayout),
    Text(TextLayout),
    Pose(PoseLayout),
    Spectrum(SpectrumLayout),
}

impl AreaCoder {
    pub const fn channels(&self) -> NonZeroU16 {
        match self {
            Self::Boolean(layout) => layout.channels(),
            Self::Percentage(layout) => layout.channels(),
            Self::Picture(layout) => layout.channels(),
            Self::Grid(layout) => layout.channels(),
            Self::Text(layout) => layout.channels(),
            Self::Pose(layout) => layout.channels(),
            Self::Spectrum(layout) => layout.channels(),
        }
    }

    /// The scratch columns a decode of this area needs.
    pub const fn scratch_columns(&self) -> usize {
        match self {
            Self::Boolean(layout) => layout.scratch_columns(),
            Self::Percentage(layout) => layout.scratch_columns(),
            Self::Picture(layout) => layout.scratch_columns(),
            Self::Grid(layout) => layout.scratch_columns(),
            Self::Text(layout) => layout.scratch_columns(),
            Self::Pose(layout) => layout.scratch_columns(),
            Self::Spectrum(layout) => layout.scratch_columns(),
        }
    }
}

/// The coders of the areas of a unit, in the order of their numbers. Never more than `MAX_AREAS`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AreaCoders {
    coders: [Option<AreaCoder>; MAX_AREAS],
}

impl AreaCoders {
    /// The coder of the area with this number.
    pub fn get(&self, area: u8) -> Option<&AreaCoder> {
        self.coders.get(usize::from(area))?.as_ref()
    }

    /// The coders in the order of the area numbers.
    pub fn iter(&self) -> impl Iterator<Item = &AreaCoder> {
        self.coders.iter().flatten()
    }

    /// The number of areas.
    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The coder of a whole unit. Made from a checked request, so it always fits the areas
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum UnitCoder {
    /// Each area is read or written on its own, in the order of their numbers
    Areas(AreaCoders),
    Servo(ServoLayout),
    Gaze(GazeLayout),
    Sliders(SlidersLayout),
    Pointer(PointerLayout),
    /// The notes and the controls of an instrument, read and written together
    Midi(MidiLayout),
}

impl UnitCoder {
    /// The scratch columns a decode needs. The areas of `Areas` are read one after another,
    /// so it is the most any one of them needs.
    pub fn scratch_columns(&self) -> usize {
        match self {
            Self::Areas(areas) => areas.iter().map(AreaCoder::scratch_columns).max().unwrap_or(0),
            Self::Servo(layout) => layout.scratch_columns(),
            Self::Gaze(layout) => layout.scratch_columns(),
            Self::Sliders(layout) => layout.scratch_columns(),
            Self::Pointer(layout) => layout.scratch_columns(),
            Self::Midi(layout) => layout.scratch_columns(),
        }
    }
}

impl CheckedUnit {
    /// The coder of the unit, from the sizes, codings, frames and channels of the checked
    /// request.
    pub fn coder(&self) -> Result<UnitCoder, CoderError> {
        let definition = self.unit().definition();
        let channels = self.channels();
        let placement = self.placement();
        let size = |index: usize| self.channel_size(index);
        let depth = |index: usize| size(index)[2];
        match definition.coder {
            CoderRule::Boolean
            | CoderRule::Percentage
            | CoderRule::PercentageZeroWhenSilent
            | CoderRule::Picture
            | CoderRule::Grid
            | CoderRule::Text
            | CoderRule::Pose
            | CoderRule::Spectrum => {
                let mut coders = [None; MAX_AREAS];
                for (index, (slot, area)) in coders.iter_mut().zip(definition.areas).enumerate() {
                    let coding = area.coding.resolve(self.frames(), placement).with_pose_schema(self.pose_schema());
                    *slot = Some(match (definition.coder, coding) {
                        (CoderRule::Boolean, AreaCoding::Boolean) => AreaCoder::Boolean(BooleanLayout::new(channels)),
                        (
                            CoderRule::Percentage,
                            AreaCoding::Percentage {
                                values, signed, placement, ..
                            },
                        ) => AreaCoder::Percentage(PercentageLayout::new(channels, values, signed, placement, depth(index))?),
                        (CoderRule::PercentageZeroWhenSilent, AreaCoding::Percentage { placement, .. }) => {
                            AreaCoder::Percentage(PercentageLayout::muscle(channels, placement, depth(index))?)
                        }
                        (CoderRule::Picture, AreaCoding::Picture { .. }) => {
                            // The depth of the area is the number of colours
                            let [width, height, colours] = size(index);
                            let colours = Colours::from_count(colours).ok_or(CoderError::BadLayout)?;
                            AreaCoder::Picture(PictureLayout::new(channels, PictureShape::new(width, height, colours)?)?)
                        }
                        (CoderRule::Grid, AreaCoding::Grid { .. }) => {
                            let [width, height, depth] = size(index);
                            AreaCoder::Grid(GridLayout::new(channels, width, height, depth)?)
                        }
                        (CoderRule::Text, AreaCoding::Grid { .. }) => AreaCoder::Text(TextLayout::new(channels, depth(index))?),
                        (CoderRule::Pose, AreaCoding::Pose { .. }) => {
                            // The depth of the area is the number of joints
                            let [width, height, joints] = size(index);
                            AreaCoder::Pose(PoseLayout::new(channels, width, height, joints)?)
                        }
                        (CoderRule::Spectrum, AreaCoding::Grid { .. }) => {
                            let [columns, phase_steps, _] = size(index);
                            AreaCoder::Spectrum(SpectrumLayout::new(channels, columns, phase_steps)?)
                        }
                        _ => return Err(CoderError::BadLayout),
                    });
                }
                Ok(UnitCoder::Areas(AreaCoders { coders }))
            }
            CoderRule::Midi => {
                let (notes, controls) = (size(0)[0], size(1)[0]);
                let mut codings = definition
                    .areas
                    .iter()
                    .map(|area| area.coding.resolve(self.frames(), placement).with_pose_schema(self.pose_schema()));
                match (codings.next(), codings.next()) {
                    (
                        Some(AreaCoding::Grid { .. }),
                        Some(AreaCoding::Percentage {
                            values: ValueCount::One,
                            signed: false,
                            ..
                        }),
                    ) if controls as usize == MidiControl::COUNT => Ok(UnitCoder::Midi(MidiLayout::new(channels, notes, placement, depth(1))?)),
                    _ => Err(CoderError::BadLayout),
                }
            }
            CoderRule::Servo => Ok(UnitCoder::Servo(ServoLayout::new(
                channels,
                placement,
                depth(0),
                depth(1),
                Some(depth(2)),
            )?)),
            CoderRule::Gaze => {
                let [width, height, centre_depth] = size(0);
                let whole_width = width.checked_mul(u32::from(channels.get())).ok_or(CoderError::BadLayout)?;
                Ok(UnitCoder::Gaze(GazeLayout::new(
                    channels,
                    placement,
                    [whole_width, height, centre_depth],
                    depth(1),
                )?))
            }
            CoderRule::Sliders => Ok(UnitCoder::Sliders(SlidersLayout::new(placement, self.frames(), depth(0))?)),
            CoderRule::SpatialPointer | CoderRule::AngularPointer => {
                let kind = if definition.coder == CoderRule::SpatialPointer {
                    PointerKind::Spatial
                } else {
                    PointerKind::Angular
                };
                let form = pointer_form(self.frames(), size(0)[0]).ok_or(CoderError::BadLayout)?;
                Ok(UnitCoder::Pointer(PointerLayout::new(channels, kind, form, placement, depth(0))?))
            }
        }
    }
}

/// The form of a pointer area with this width, if it has one.
fn pointer_form(frames: Frames, width: u32) -> Option<PointerForm> {
    match (frames, width) {
        (Frames::Incremental, 6) => Some(PointerForm::Incremental),
        (Frames::Absolute, 3) => Some(PointerForm::Absolute),
        (Frames::Absolute, 1) => Some(PointerForm::AbsoluteOneColumn),
        _ => None,
    }
}

/// The columns per channel that the coder of a unit needs in one of its areas. The one place
/// that says it: a request is refused when the area is narrower. `size` is that of one channel.
pub(in crate::feagi_io_units) fn columns_needed(
    definition: &UnitDefinition,
    index: usize,
    coding: AreaCoding,
    frames: Frames,
    channels: NonZeroU16,
    size: [u32; 3],
) -> u32 {
    match definition.coder {
        CoderRule::Boolean => 1,
        CoderRule::Percentage | CoderRule::PercentageZeroWhenSilent => match coding {
            AreaCoding::Percentage {
                values, signed, placement, ..
            } => columns_of(values, signed, placement),
            _ => 0,
        },
        CoderRule::Servo => [1, 2, 1].get(index).copied().unwrap_or(0),
        CoderRule::Gaze => {
            // A centre plane is a place and needs no columns; otherwise two per channel
            let [width, height, depth] = size;
            if index != 0 {
                1
            } else if is_plane(width.saturating_mul(u32::from(channels.get())), height, depth) {
                0
            } else {
                2
            }
        }
        CoderRule::Sliders => sliders::columns_of(frames) as u32,
        CoderRule::SpatialPointer | CoderRule::AngularPointer => pointer_form(frames, size[0]).map_or(0, PointerForm::columns),
        CoderRule::Midi => {
            if index == 1 {
                MidiControl::COUNT as u32
            } else {
                0
            }
        }
        CoderRule::Picture | CoderRule::Grid | CoderRule::Text | CoderRule::Pose | CoderRule::Spectrum => 0,
    }
}
