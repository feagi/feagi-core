//! Pointers: three numbers per channel, either a place (absolute) or a push (incremental).
//! A spatial pointer reads places as 0 to 1; an angular pointer reads them as -1 to 1.

use core::num::{NonZeroU16, NonZeroU32};

use super::percentage::Column;
use super::{check_depth, require_len, CoderError, Voxel};
use crate::coding::Placement;

/// The columns of an absolute area with three axes.
const ABSOLUTE_COLUMNS: u32 = 3;
/// The columns of an incremental area: up and down for each axis.
const INCREMENTAL_COLUMNS: u32 = 6;

/// Which numbers a pointer reads.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PointerKind {
    /// Places along three axes, 0 to 1
    Spatial,
    /// Angles around three axes, -1 to 1
    Angular,
}

/// How the columns of a pointer area are used.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PointerForm {
    /// Three columns, one per axis; all three must fire in a burst
    Absolute,
    /// One column, the first axis only (spatial pointers)
    AbsoluteOneColumn,
    /// Six columns: up and down for each axis; one is enough, silent axes read 0
    Incremental,
}

impl PointerForm {
    /// The columns of one channel in this form.
    pub(crate) const fn columns(self) -> u32 {
        match self {
            Self::Absolute => ABSOLUTE_COLUMNS,
            Self::AbsoluteOneColumn => 1,
            Self::Incremental => INCREMENTAL_COLUMNS,
        }
    }
}

/// What the decoder keeps of one pointer channel between bursts.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PointerState {
    values: [f32; 3],
}

impl PointerState {
    /// The last three numbers read.
    pub const fn values(&self) -> [f32; 3] {
        self.values
    }
}

/// An area of pointers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PointerLayout {
    channels: NonZeroU16,
    kind: PointerKind,
    form: PointerForm,
    placement: Placement,
    depth: NonZeroU32,
}

impl PointerLayout {
    /// A layout, or an error when the depth is 0 or too deep. A unit's coder comes from
    /// `CheckedUnit::coder`. An angular pointer with one column never gives
    /// a value, as it needs three.
    pub fn new(channels: NonZeroU16, kind: PointerKind, form: PointerForm, placement: Placement, depth: u32) -> Result<Self, CoderError> {
        Ok(Self {
            channels,
            kind,
            form,
            placement,
            depth: check_depth(depth)?,
        })
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    /// The scratch columns a decode needs: the columns of one channel times the channels.
    pub const fn scratch_columns(&self) -> usize {
        self.form.columns() as usize * self.channels.get() as usize
    }

    /// Reads the voxels of one burst. `scratch` needs one column per column of the area,
    /// `states` and `changed` one entry per channel. A channel keeps its last numbers when
    /// nothing valid came.
    pub fn decode<'v>(
        &self,
        voxels: impl Iterator<Item = &'v Voxel>,
        scratch: &mut [Column],
        states: &mut [PointerState],
        changed: &mut [bool],
    ) -> Result<(), CoderError> {
        let channels = usize::from(self.channels.get());
        let per_channel = self.form.columns() as usize;
        require_len(scratch.len(), channels * per_channel)?;
        require_len(states.len(), channels)?;
        require_len(changed.len(), channels)?;
        let scratch = scratch.get_mut(..channels * per_channel).ok_or(CoderError::BadLayout)?;
        scratch.iter_mut().for_each(Column::clear);
        for (x, z) in voxels.filter_map(Voxel::live_xz) {
            if z < self.depth.get() {
                if let Some(column) = scratch.get_mut(x as usize) {
                    column.add(self.placement, z);
                }
            }
        }
        for ((columns, state), flag) in scratch.chunks(per_channel).zip(states.iter_mut()).zip(changed.iter_mut()) {
            let values = match self.form {
                PointerForm::Incremental => self.push(columns),
                PointerForm::Absolute | PointerForm::AbsoluteOneColumn => self.place(columns),
            };
            if let Some(values) = values {
                state.values = values;
                *flag = true;
            }
        }
        Ok(())
    }

    /// The unsigned number of an axis, or `None` when its column has no voxels.
    fn axis(&self, column: Option<&Column>) -> Option<f32> {
        let column = column.filter(|column| column.has_voxels())?;
        Some(column.unsigned_value(self.placement, self.depth.get()))
    }

    /// The place of a channel, or `None` unless every axis fired. An angle in linear placement
    /// reads the depth as +1 down to -1; in fractional placement its sum maps onto -1 to 1.
    fn place(&self, columns: &[Column]) -> Option<[f32; 3]> {
        let read = |index: usize| -> Option<f32> {
            let column = columns.get(index).filter(|column| column.has_voxels())?;
            Some(match (self.kind, self.placement) {
                (PointerKind::Spatial, _) => column.unsigned_value(self.placement, self.depth.get()).clamp(0.0, 1.0),
                (PointerKind::Angular, Placement::Linear) => column.along_depth_value(self.depth.get()).clamp(-1.0, 1.0),
                (PointerKind::Angular, Placement::Fractional) => {
                    (column.unsigned_value(self.placement, self.depth.get()) * 2.0 - 1.0).clamp(-1.0, 1.0)
                }
            })
        };
        let first = read(0)?;
        if self.form == PointerForm::AbsoluteOneColumn {
            return (self.kind == PointerKind::Spatial).then_some([first, 0.0, 0.0]);
        }
        Some([first, read(1)?, read(2)?])
    }

    /// The push of a channel, or `None` when no axis fired.
    fn push(&self, columns: &[Column]) -> Option<[f32; 3]> {
        let mut out = [0.0_f32; 3];
        let mut any = false;
        for (axis, slot) in out.iter_mut().enumerate() {
            let (up, down) = (self.axis(columns.get(axis * 2)), self.axis(columns.get(axis * 2 + 1)));
            if up.is_none() && down.is_none() {
                continue;
            }
            any = true;
            *slot = (up.unwrap_or(0.0) - down.unwrap_or(0.0)).clamp(-1.0, 1.0);
        }
        any.then_some(out)
    }
}
