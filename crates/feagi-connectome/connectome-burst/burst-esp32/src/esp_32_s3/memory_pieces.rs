//! The pieces of memory that a program hands over for a brain, and how they are cut into its arrays

use super::connectome::POTENTIALS_ALIGNMENT;
use super::memory_plan::{S3MemoryItem, S3MemoryPlace, S3MemoryPlan};
use super::saving::S3LoadingError;
use bump_into::BumpInto;
use core::mem::MaybeUninit;

/// What the pieces consist of, so that each begins at a multiple of [`POTENTIALS_ALIGNMENT`]
#[derive(Clone, Copy)]
#[repr(C, align(16))]
pub struct S3MemoryUnit(pub [u8; POTENTIALS_ALIGNMENT]);

pub type S3MemoryPiece = &'static mut [MaybeUninit<S3MemoryUnit>];

pub const MOST_PIECES: usize = 8;

/// In the order of their sizes in [`super::saving::S3SavedBrain::plan`]
pub type S3MemoryPieces = heapless::Vec<S3MemoryPiece, MOST_PIECES>;

/// Cuts the arrays of a plan one after another, in its order
pub(super) struct Cutter<'p> {
    places: core::slice::Iter<'p, S3MemoryPlace>,
    pieces: heapless::Vec<BumpInto<'static>, MOST_PIECES>,
}

impl<'p> Cutter<'p> {
    pub fn new(plan: &'p S3MemoryPlan, pieces: S3MemoryPieces) -> Self {
        Self {
            places: plan.places().iter(),
            pieces: pieces.into_iter().map(BumpInto::from_slice).collect(),
        }
    }

    /// An array with the first `count` of the `values`. Fewer of them are damage, more are left where they are
    pub fn cut<T>(&mut self, item: S3MemoryItem, count: u32, values: impl Iterator<Item = T>) -> Result<&'static mut [T], S3LoadingError> {
        let [array] = self.cut_each(item, count, [values])?;
        Ok(array)
    }

    /// Several arrays side by side, which the plan has as one
    pub fn cut_each<T, const N: usize>(
        &mut self,
        item: S3MemoryItem,
        count: u32,
        values: [impl Iterator<Item = T>; N],
    ) -> Result<[&'static mut [T]; N], S3LoadingError> {
        let place = self.places.next().filter(|place| place.item == item && place.count == count);
        let piece = place.and_then(|place| self.pieces.get(place.piece)).ok_or(S3LoadingError::NotAsPlanned)?;
        let mut error = None;
        let arrays = values.map(|values| match piece.alloc_n_with(count as usize, values) {
            Ok(array) if array.len() == count as usize => array,
            Ok(_) => {
                error = Some(S3LoadingError::Damaged);
                &mut []
            }
            Err(_) => {
                error = Some(S3LoadingError::NotAsPlanned);
                &mut []
            }
        });
        error.map_or(Ok(arrays), Err)
    }
}
