//! Segmentation: one camera picture is cut into nine pictures by the gaze. The middle one is the
//! centre, which the gaze moves and resizes, and the eight around it are what is left. Each cut is
//! then shrunk or stretched to the shape of its area, and made grey when the area has one colour.
//!
//! Everything here is 32-bit arithmetic in the order the old core used, so the cuts and the pixels
//! are the same.

use core::num::NonZeroU16;

use super::gaze::GazeState;
use super::picture::{round_to_byte, write_voxels, wrong_length, Colours, PictureLayout, PictureShape};
use super::unit::{AreaCoder, AreaCoders};
use super::{require_len, CoderError, SinkFull, Voxel};

/// The number of pictures one camera picture is cut into.
pub const PARTS: usize = 9;
/// The part in the middle, whose shape sets the aspect of the cut.
const CENTRE: usize = 4;
/// The smallest camera picture, in width and in height.
const SMALLEST_CAMERA: u32 = 3;

/// The weights of red, green and blue when a picture turns grey, as `(red, green, blue)`.
type Weights = (f32, f32, f32);
const LINEAR_WEIGHTS: Weights = (0.2126, 0.7152, 0.0722);
const GAMMA_WEIGHTS: Weights = (0.299, 0.587, 0.114);

/// Which weights make a pixel grey. Only used for that.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ColourSpace {
    Linear,
    Gamma,
}

impl ColourSpace {
    const fn weights(self) -> Weights {
        match self {
            Self::Linear => LINEAR_WEIGHTS,
            Self::Gamma => GAMMA_WEIGHTS,
        }
    }
}

/// The grey of a pixel: `(r * R + g * G) + b * B`, rounded to a byte.
fn grey_of(red: u8, green: u8, blue: u8, space: ColourSpace) -> u8 {
    let (r_weight, g_weight, b_weight) = space.weights();
    round_to_byte(r_weight * f32::from(red) + g_weight * f32::from(green) + b_weight * f32::from(blue))
}

/// The piece of the camera picture one part is made from, and how it is stretched.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Cut {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    /// Source pixels per output pixel, across and down
    scale_x: f32,
    scale_y: f32,
}

impl Cut {
    const EMPTY: Self = Self {
        left: 0,
        top: 0,
        width: 1,
        height: 1,
        scale_x: 0.0,
        scale_y: 0.0,
    };

    /// The cut from `left, top` (included) to `right, bottom` (not included) shown in a picture of this shape.
    fn new(left: u32, top: u32, right: u32, bottom: u32, out: &PictureShape) -> Result<Self, CoderError> {
        if right <= left || bottom <= top {
            return Err(CoderError::NoCentrePixel);
        }
        let (width, height) = (right - left, bottom - top);
        Ok(Self {
            left,
            top,
            width,
            height,
            scale_x: width as f32 / out.width() as f32,
            scale_y: height as f32 / out.height() as f32,
        })
    }

    /// The pixel of the cut an output pixel is taken from: the whole part of its place times the
    /// scale, and never past the last pixel of the cut.
    fn source(&self, row: u32, column: u32) -> (u32, u32) {
        let last = |size: u32| size.saturating_sub(1);
        let down = ((row as f32 * self.scale_y) as u32).min(last(self.height));
        let across = ((column as f32 * self.scale_x) as u32).min(last(self.width));
        (self.top + down, self.left + across)
    }
}

/// Cuts a camera picture into nine by the gaze.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Segmentation {
    camera: PictureShape,
    outs: [PictureShape; PARTS],
    channels: NonZeroU16,
    cuts: [Cut; PARTS],
    space: ColourSpace,
}

impl Segmentation {
    /// A segmentation for a camera of this shape. `coders` are the nine picture areas of a
    /// Segmented Vision unit, from `CheckedUnit::coder`, in the order lower left, lower middle,
    /// lower right, middle left, centre, middle right, upper left, upper middle, upper right.
    /// A camera below 3 x 3, a camera of two colours, an area with more colours than the camera
    /// and a gaze whose centre has no pixel are refused.
    pub fn new(camera: PictureShape, coders: &AreaCoders, gaze: GazeState, space: ColourSpace) -> Result<Self, CoderError> {
        if camera.colours() == Colours::RedGreen {
            return Err(CoderError::CameraColours);
        }
        if camera.width() < SMALLEST_CAMERA || camera.height() < SMALLEST_CAMERA {
            return Err(CoderError::CameraTooSmall);
        }
        if coders.len() != PARTS {
            return Err(CoderError::BadLayout);
        }
        let mut layouts = [None::<PictureLayout>; PARTS];
        for (part, layout) in layouts.iter_mut().enumerate() {
            match coders.get(part as u8) {
                Some(AreaCoder::Picture(found)) => *layout = Some(*found),
                _ => return Err(CoderError::BadLayout),
            }
        }
        let first = layouts[0].ok_or(CoderError::BadLayout)?;
        let channels = first.channels();
        let mut outs = [first.shape(); PARTS];
        for (part, (out, layout)) in outs.iter_mut().zip(layouts).enumerate() {
            let layout = layout.ok_or(CoderError::BadLayout)?;
            if layout.channels() != channels {
                return Err(CoderError::BadLayout);
            }
            if layout.shape().colours().count() > camera.colours().count() {
                return Err(CoderError::MoreColoursOut { part: part as u8 });
            }
            *out = layout.shape();
        }
        let mut segmentation = Self {
            camera,
            outs,
            channels,
            cuts: [Cut::EMPTY; PARTS],
            space,
        };
        segmentation.set_gaze(gaze)?;
        Ok(segmentation)
    }

    /// Moves and resizes the centre. On an error the old gaze stays.
    pub fn set_gaze(&mut self, gaze: GazeState) -> Result<(), CoderError> {
        let in_range = |value: f32| (0.0..=1.0).contains(&value);
        if !(in_range(gaze.x()) && in_range(gaze.y()) && in_range(gaze.size())) {
            return Err(CoderError::GazeOutOfRange);
        }
        let [left, top, right, bottom] = self.centre_corners(gaze);
        let (width, height) = (self.camera.width(), self.camera.height());
        let across = [0, left, right, width];
        let down = [0, top, bottom, height];
        let mut cuts = [Cut::EMPTY; PARTS];
        for (part, (cut, out)) in cuts.iter_mut().zip(&self.outs).enumerate() {
            // part 0 is the lowest row of the picture, which has the largest Y
            let (column, row) = (part % 3, 2 - part / 3);
            let (Some(x0), Some(x1), Some(y0), Some(y1)) = (across.get(column), across.get(column + 1), down.get(row), down.get(row + 1)) else {
                return Err(CoderError::BadLayout);
            };
            *cut = Cut::new(*x0, *y0, *x1, *y1, out)?;
        }
        self.cuts = cuts;
        Ok(())
    }

    /// The corners of the centre in camera pixels: left, top, right, bottom (not included).
    /// The sizes are worked out as fractions of the camera, as the old core did.
    fn centre_corners(&self, gaze: GazeState) -> [u32; 4] {
        let centre = &self.outs[CENTRE];
        let (centre_width, centre_height) = (centre.width(), centre.height());
        let size = gaze.size();
        // the longer side of the centre area is the whole size, the shorter one keeps its aspect
        let (fraction_across, fraction_down) = if centre_width > centre_height {
            let shorter = centre_height as f32 / centre_width as f32;
            (shorter * size, size)
        } else {
            let shorter = centre_width as f32 / centre_height as f32;
            (size, shorter * size)
        };
        // the centre may not leave the picture; in an image Y grows downward
        let middle = |position: f32, fraction: f32| {
            let min = fraction / 2.0;
            let max = 1.0 - min;
            (position * (max - min)) + min
        };
        let across = middle(gaze.x(), fraction_across);
        let down = middle(1.0 - gaze.y(), fraction_down);
        let (camera_width, camera_height) = (self.camera.width(), self.camera.height());
        let left = across - (fraction_across / 2.0);
        let top = down - (fraction_down / 2.0);
        let right = across + (fraction_across / 2.0);
        let bottom = down + (fraction_down / 2.0);
        // These fractions are not below 0 (a hair below 0 is lifted to 1 anyway), so the whole part is the floor
        let pixel = |fraction: f32, side: u32| (fraction * side as f32) as i32;
        let lower = |fraction: f32, side: u32| u32::try_from(pixel(fraction, side).max(1)).unwrap_or(1);
        let upper = |fraction: f32, side: u32| u32::try_from(pixel(fraction, side).min(side as i32 - 1)).unwrap_or(0);
        [
            lower(left, camera_width),
            lower(top, camera_height),
            upper(right, camera_width),
            upper(bottom, camera_height),
        ]
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    /// The shape of the picture of a part.
    pub fn shape_of(&self, part: u8) -> Option<PictureShape> {
        self.outs.get(usize::from(part)).copied()
    }

    /// The byte of the picture of a part at row, column and colour. The one place that reads the camera.
    fn pixel(&self, camera: &[u8], part: usize, row: u32, column: u32, colour: u32) -> u8 {
        let (Some(cut), Some(out)) = (self.cuts.get(part), self.outs.get(part)) else {
            return 0;
        };
        let (source_row, source_column) = cut.source(row, column);
        let byte = |colour: u32| {
            self.camera
                .index(source_row, source_column, colour)
                .and_then(|index| camera.get(index))
                .copied()
                .unwrap_or(0)
        };
        if out.colours() == Colours::Grey && self.camera.colours().count() >= 3 {
            grey_of(byte(0), byte(1), byte(2), self.space)
        } else {
            byte(colour)
        }
    }

    fn check_input(&self, camera: &[u8], part: u8) -> Result<(PictureShape, usize), CoderError> {
        let bytes = self.camera.bytes()?;
        if camera.len() != bytes {
            return Err(wrong_length(bytes, camera.len()));
        }
        let out = self.shape_of(part).ok_or(CoderError::NoSuchPart { part })?;
        Ok((out, usize::from(part)))
    }

    /// Fills `out` with the picture of a part: rows from the top, then columns, then colours.
    /// `out` needs the bytes of the shape of the part.
    pub fn cut(&self, camera: &[u8], part: u8, out: &mut [u8]) -> Result<(), CoderError> {
        let (shape, part) = self.check_input(camera, part)?;
        let bytes = shape.bytes()?;
        require_len(out.len(), bytes)?;
        for ((row, column, colour), byte) in shape.places(0..shape.height()).zip(out.iter_mut()) {
            *byte = self.pixel(camera, part, row, column, colour);
        }
        Ok(())
    }

    /// The voxels of a part for one channel. The same as `cut` followed by `PictureLayout::encode`,
    /// without a buffer for the picture.
    pub fn encode(&self, channel: u16, camera: &[u8], part: u8, write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        let (shape, part) = self.check_input(camera, part)?;
        if channel >= self.channels.get() {
            return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
        }
        let first_x = u32::from(channel) * shape.width();
        write_voxels(
            &shape,
            first_x,
            0..shape.height(),
            |row, column, colour| Some(self.pixel(camera, part, row, column, colour)),
            write,
        )
    }
}
