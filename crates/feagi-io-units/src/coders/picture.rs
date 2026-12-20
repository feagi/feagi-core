//! Pictures: a picture is bytes, rows from the top, then columns, then colours, and no other
//! order. A voxel sits at `(channel * width + column, height - 1 - row, colour)` and fires with the
//! byte as its strength.

use core::num::{NonZeroU16, NonZeroU32};

use super::{require_len, CoderError, SinkFull, Voxel};

/// The strength of the largest byte, and the largest value a pixel can have.
const BYTE_MAX: f32 = 255.0;
/// Bytes of 1 and below are left out when a picture is written: they are dark noise.
const LOWEST_WRITTEN: u8 = 1;
/// A decoder reads the colours below this one: red, green and blue.
const MAX_READ_COLOUR: u32 = 3;
/// The rest of a number from this on is rounded up.
const HALF: f32 = 0.5;

/// How many colours a pixel has.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Colours {
    Grey = 1,
    RedGreen = 2,
    Rgb = 3,
    Rgba = 4,
}

impl Colours {
    /// The number of colours as a plain number.
    pub const fn count(self) -> u32 {
        self as u32
    }

    /// The colours of a depth: 1 to 4 colours, nothing else.
    pub const fn from_count(count: u32) -> Option<Self> {
        match count {
            1 => Some(Self::Grey),
            2 => Some(Self::RedGreen),
            3 => Some(Self::Rgb),
            4 => Some(Self::Rgba),
            _ => None,
        }
    }
}

/// The width, height and colours of one picture.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PictureShape {
    width: NonZeroU32,
    height: NonZeroU32,
    colours: Colours,
}

impl PictureShape {
    /// A shape, or an error when the width or the height is 0 or the picture needs more bytes
    /// than a number of 32 bits counts.
    pub fn new(width: u32, height: u32, colours: Colours) -> Result<Self, CoderError> {
        let shape = Self {
            width: NonZeroU32::new(width).ok_or(CoderError::BadLayout)?,
            height: NonZeroU32::new(height).ok_or(CoderError::BadLayout)?,
            colours,
        };
        shape.bytes()?;
        Ok(shape)
    }

    pub const fn width(&self) -> u32 {
        self.width.get()
    }

    pub const fn height(&self) -> u32 {
        self.height.get()
    }

    pub const fn colours(&self) -> Colours {
        self.colours
    }

    /// The bytes of one picture: width times height times colours, or an error when that does
    /// not fit in 32 bits.
    pub fn bytes(&self) -> Result<usize, CoderError> {
        let bytes = self
            .width
            .get()
            .checked_mul(self.height.get())
            .and_then(|pixels| pixels.checked_mul(self.colours.count()))
            .ok_or(CoderError::PictureTooLarge)?;
        usize::try_from(bytes).map_err(|_| CoderError::PictureTooLarge)
    }

    /// Every place of a picture in the order of its bytes: rows from the top, then columns, then colours.
    pub(crate) fn places(&self) -> impl Iterator<Item = (u32, u32, u32)> {
        let (width, colours) = (self.width(), self.colours.count());
        (0..self.height()).flat_map(move |row| (0..width).flat_map(move |column| (0..colours).map(move |colour| (row, column, colour))))
    }

    /// The place of a byte in a picture of this shape, or `None` outside it.
    pub(crate) fn index(&self, row: u32, column: u32, colour: u32) -> Option<usize> {
        if row >= self.height() || column >= self.width() || colour >= self.colours.count() {
            return None;
        }
        let pixel = row * self.width() + column;
        usize::try_from(pixel * self.colours.count() + colour).ok()
    }
}

/// A strength as a byte: 0 to 255, rounded with halves up, and not-a-number gives 0. The whole
/// part and the rest are compared, so no `libm` is needed.
pub(crate) fn round_to_byte(value: f32) -> u8 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    if value >= BYTE_MAX {
        return u8::MAX;
    }
    // `as` drops the fraction of a number that is not negative
    let whole = value as u8;
    let rest = value - f32::from(whole);
    if rest >= HALF {
        whole + 1
    } else {
        whole
    }
}

/// Writes the voxels of one picture. `byte_at` gives the byte at row, column and colour, which
/// all lie inside `shape`; `first_x` is the column where the picture of the channel starts.
/// Every picture writer goes through here, so the order and the limit exist once.
pub(crate) fn write_voxels(
    shape: &PictureShape,
    first_x: u32,
    mut byte_at: impl FnMut(u32, u32, u32) -> u8,
    mut write: impl FnMut(Voxel) -> Result<(), SinkFull>,
) -> Result<(), CoderError> {
    for (row, column, colour) in shape.places() {
        let byte = byte_at(row, column, colour);
        if byte > LOWEST_WRITTEN {
            write(Voxel::new(first_x + column, shape.height() - 1 - row, colour, f32::from(byte)))?;
        }
    }
    Ok(())
}

/// An area of pictures side by side, one per channel.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PictureLayout {
    channels: NonZeroU16,
    shape: PictureShape,
}

impl PictureLayout {
    /// A unit's coder comes from `CheckedUnit::coder`. The width of all channels must fit in 32 bits.
    pub fn new(channels: NonZeroU16, shape: PictureShape) -> Result<Self, CoderError> {
        u32::from(channels.get()).checked_mul(shape.width()).ok_or(CoderError::PictureTooLarge)?;
        shape.bytes()?;
        Ok(Self { channels, shape })
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn shape(&self) -> PictureShape {
        self.shape
    }

    /// The scratch columns a decode needs: none, the pictures are written into the caller's buffer.
    pub const fn scratch_columns(&self) -> usize {
        0
    }

    /// The bytes of the pictures of all channels, which `decode` needs.
    pub fn bytes_total(&self) -> Result<usize, CoderError> {
        self.shape
            .bytes()?
            .checked_mul(usize::from(self.channels.get()))
            .ok_or(CoderError::PictureTooLarge)
    }

    /// The voxels of one channel's picture, in the order of its bytes. Every byte above 1 is
    /// written; the picture must have exactly the bytes of the shape.
    pub fn encode(&self, channel: u16, picture: &[u8], write: impl FnMut(Voxel) -> Result<(), SinkFull>) -> Result<(), CoderError> {
        let first_x = self.first_x(channel)?;
        let bytes = self.shape.bytes()?;
        if picture.len() != bytes {
            return Err(wrong_length(bytes, picture.len()));
        }
        write_voxels(
            &self.shape,
            first_x,
            |row, column, colour| {
                self.shape
                    .index(row, column, colour)
                    .and_then(|index| picture.get(index))
                    .copied()
                    .unwrap_or(0)
            },
            write,
        )
    }

    /// The column where the picture of a channel starts.
    pub(crate) fn first_x(&self, channel: u16) -> Result<u32, CoderError> {
        if channel >= self.channels.get() {
            return Err(CoderError::UnknownChannel { channel: u32::from(channel) });
        }
        Ok(u32::from(channel) * self.shape.width())
    }

    /// Reads the voxels of one burst into the pictures of the channels, one after another in
    /// `pictures`. A voxel outside the area, or of a colour the shape does not have, is skipped;
    /// a strength of 0 is not. A later voxel wins.
    ///
    /// The first voxel that lands in a channel whose flag in `changed` is false sets its whole
    /// picture to 0 and the flag to true. The flags are never cleared here: the caller clears
    /// them at the start of a burst, and may hand over one burst in several parts, so a channel
    /// is cleared once per burst. A channel without voxels keeps its picture.
    pub fn decode<'v>(&self, voxels: impl Iterator<Item = &'v Voxel>, pictures: &mut [u8], changed: &mut [bool]) -> Result<(), CoderError> {
        let per_picture = self.shape.bytes()?;
        let channels = usize::from(self.channels.get());
        let pictures = {
            let total = self.bytes_total()?;
            require_len(pictures.len(), total)?;
            pictures.get_mut(..total).ok_or(CoderError::BadLayout)?
        };
        require_len(changed.len(), channels)?;
        let width = self.shape.width();
        let height = self.shape.height();
        let whole_width = u32::from(self.channels.get()).saturating_mul(width);
        for voxel in voxels {
            let [x, y, z] = voxel.xyz();
            // colour 3 and up is never read, so the alpha of four colours stays 0
            if x >= whole_width || y >= height || z >= self.shape.colours.count().min(MAX_READ_COLOUR) {
                continue;
            }
            let (channel, column) = ((x / width) as usize, x % width);
            let first = channel * per_picture;
            let Some(picture) = pictures.get_mut(first..first + per_picture) else {
                continue;
            };
            if let Some(flag) = changed.get_mut(channel) {
                if !*flag {
                    picture.fill(0);
                    *flag = true;
                }
            }
            if let Some(byte) = self.shape.index(height - 1 - y, column, z).and_then(|index| picture.get_mut(index)) {
                *byte = round_to_byte(voxel.strength_value());
            }
        }
        Ok(())
    }
}

/// An error for a picture or buffer of the wrong length.
pub(crate) fn wrong_length(expected: usize, got: usize) -> CoderError {
    CoderError::WrongPictureLength {
        expected: u32::try_from(expected).unwrap_or(u32::MAX),
        got: u32::try_from(got).unwrap_or(u32::MAX),
    }
}
