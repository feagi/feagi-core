//! Only the changed pixels of a picture. A byte counts as changed by how far it is from the byte
//! of the picture before, which the program keeps as `last`.

use core::ops::{Range, RangeInclusive};

use super::picture::{write_voxels, wrong_length, PictureLayout, PictureShape};
use super::{CoderError, SinkFull, Voxel};

/// The limits for which bytes count as changed and how many may change in one picture. The program keeps `last` and
/// replaces it after every picture that was sent or was `TooLarge`: a bright still scene would stay `TooLarge` otherwise.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PictureChanges {
    shape: PictureShape,
    smallest: u8,
    largest: u8,
    fewest: u32,
    most: u32,
}

/// Whether the changed bytes of a whole picture are few or many enough to send it.
#[must_use]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ChangedShare {
    TooSmall,
    Allowed,
    TooLarge,
}

impl PictureChanges {
    /// `change`: which changes of a byte count. `share`: which part of the picture's bytes may change, 0 to 1.
    /// A new shape needs a new value and no `last`, also when the new picture has the same length.
    pub fn new(shape: PictureShape, change: RangeInclusive<u8>, share: RangeInclusive<f32>) -> Result<Self, CoderError> {
        let in_range = |part: &f32| (0.0..=1.0).contains(part);
        if change.is_empty() || share.is_empty() || !in_range(share.start()) || !in_range(share.end()) {
            return Err(CoderError::BadChangeRange);
        }
        let bytes = u32::try_from(shape.bytes()?).map_err(|_| CoderError::PictureTooLarge)?;
        // above 16,777,216 bytes `f32` rounds, so a share of 1 is taken as all bytes
        let count_of = |part: f32| if part >= 1.0 { bytes } else { ((part * bytes as f32) as u32).min(bytes) };
        Ok(Self {
            shape,
            smallest: *change.start(),
            largest: *change.end(),
            fewest: count_of(*share.start()),
            most: count_of(*share.end()),
        })
    }

    /// How many bytes of these rows changed, against black without a `last`. Give `encode` the same `last`.
    /// The counts of blocks of rows add up to the count of the picture.
    pub fn count(&self, last: Option<&[u8]>, picture: &[u8], rows: Range<u32>) -> Result<u32, CoderError> {
        let bytes = self.bytes_of(last, picture, &rows)?;
        let picture = picture.get(bytes.clone()).ok_or(CoderError::BadLayout)?;
        Ok(match last {
            Some(last) => {
                let last = last.get(bytes).ok_or(CoderError::BadLayout)?;
                last.iter().zip(picture).map(|(&before, &now)| u32::from(self.changed(before, now))).sum()
            }
            None => picture.iter().map(|&now| u32::from(self.changed(0, now))).sum(),
        })
    }

    /// Whether a picture may be sent. `changed` is the count of the whole picture, asked before the first block is written.
    /// After `TooLarge` make `last` this picture too, or the next one can be `TooLarge` again without end.
    pub fn share_of(&self, changed: u32) -> ChangedShare {
        if changed < self.fewest {
            ChangedShare::TooSmall
        } else if changed > self.most {
            ChangedShare::TooLarge
        } else {
            ChangedShare::Allowed
        }
    }

    /// Writes the changed bytes of these rows, but none that are now 0 or 1, as of a pixel gone black. Don't swap `last` and `picture`.
    /// Keep both until the last block, then make `last` this picture. After `SinkFull` drop the voxels and keep `last`.
    pub fn encode(
        &self,
        layout: &PictureLayout,
        channel: u16,
        last: Option<&[u8]>,
        picture: &[u8],
        rows: Range<u32>,
        write: impl FnMut(Voxel) -> Result<(), SinkFull>,
    ) -> Result<(), CoderError> {
        self.bytes_of(last, picture, &rows)?;
        if layout.shape() != self.shape {
            return Err(CoderError::BadLayout);
        }
        let first_x = layout.first_x(channel)?;
        write_voxels(
            &self.shape,
            first_x,
            rows,
            |row, column, colour| {
                let index = self.shape.index(row, column, colour)?;
                let before = match last {
                    Some(last) => *last.get(index)?,
                    None => 0,
                };
                let now = *picture.get(index)?;
                self.changed(before, now).then_some(now)
            },
            write,
        )
    }

    fn changed(&self, before: u8, now: u8) -> bool {
        let change = before.abs_diff(now);
        (change >= self.smallest) & (change <= self.largest)
    }

    /// The places of the bytes of these rows, after the rows and both lengths are checked.
    fn bytes_of(&self, last: Option<&[u8]>, picture: &[u8], rows: &Range<u32>) -> Result<Range<usize>, CoderError> {
        let height = self.shape.height();
        if rows.start > rows.end || rows.end > height {
            return Err(CoderError::RowsOutsidePicture {
                start: rows.start,
                end: rows.end,
                height,
            });
        }
        let bytes = self.shape.bytes()?;
        for given in [Some(picture), last].into_iter().flatten() {
            if given.len() != bytes {
                return Err(wrong_length(bytes, given.len()));
            }
        }
        // no more than the bytes of the picture, which fit in 32 bits
        let per_row = self.shape.width() * self.shape.colours().count();
        let place = |row: u32| usize::try_from(row * per_row).map_err(|_| CoderError::PictureTooLarge);
        Ok(place(rows.start)?..place(rows.end)?)
    }
}
