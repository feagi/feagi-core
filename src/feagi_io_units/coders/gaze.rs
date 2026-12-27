//! Gaze: where the eye looks (a centre in two numbers) and how wide it looks (a size).

use core::num::{NonZeroU16, NonZeroU32};

use super::percentage::Column;
use super::{check_depth, require_len, CoderError, Voxel, MAX_DEPTH};
use crate::feagi_io_units::coding::Placement;

/// Where a value starts before any voxel came.
const START_VALUE: f32 = 0.5;
/// Scratch columns of one channel: centre X, centre Y, size.
const COLUMNS_PER_CHANNEL: usize = 3;
/// Columns a centre written as two columns is wide.
const CENTRE_COLUMNS: u32 = 2;
/// Which numbers were commanded since they were last taken
const COMMANDED_X: u8 = 1;
const COMMANDED_Y: u8 = 2;
const COMMANDED_SIZE: u8 = 4;

/// What the decoder keeps of one gaze channel between bursts.
#[derive(Copy, Clone, Debug)]
pub struct GazeState {
    x: f32,
    y: f32,
    size: f32,
    commanded: u8,
}

/// What one gaze channel was commanded since the last take: x, y and size, each from 0 to 1, None if not commanded.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GazeCommands {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub size: Option<f32>,
}

/// Two gazes are the same if their numbers are, whatever was commanded since it was last taken
impl PartialEq for GazeState {
    fn eq(&self, other: &Self) -> bool {
        (self.x, self.y, self.size) == (other.x, other.y, other.size)
    }
}

impl GazeState {
    pub const fn new() -> Self {
        Self {
            x: START_VALUE,
            y: START_VALUE,
            size: START_VALUE,
            commanded: 0,
        }
    }

    /// A gaze from three numbers, for a caller that has them from somewhere other than a decode.
    /// They are not checked here: a segmentation refuses what is not a number from 0 to 1.
    pub const fn from_numbers(x: f32, y: f32, size: f32) -> Self {
        Self { x, y, size, commanded: 0 }
    }

    /// The centre across, 0 to 1.
    pub const fn x(&self) -> f32 {
        self.x
    }

    /// The centre down, 0 to 1.
    pub const fn y(&self) -> f32 {
        self.y
    }

    /// The size, 0 to 1.
    pub const fn size(&self) -> f32 {
        self.size
    }

    /// The numbers commanded since the last call, which forgets that they were. The numbers stay
    pub fn take_commands(&mut self) -> GazeCommands {
        let commanded = core::mem::take(&mut self.commanded);
        let number = |flag: u8, value: f32| (commanded & flag != 0).then_some(value);
        GazeCommands {
            x: number(COMMANDED_X, self.x),
            y: number(COMMANDED_Y, self.y),
            size: number(COMMANDED_SIZE, self.size),
        }
    }
}

impl Default for GazeState {
    fn default() -> Self {
        Self::new()
    }
}

/// The two areas of a gaze unit.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GazeLayout {
    channels: NonZeroU16,
    placement: Placement,
    centre: [NonZeroU32; 3],
    size_depth: NonZeroU32,
}

impl GazeLayout {
    /// `centre` is width, height, depth. One deep and wider than 2 or higher than 1 is a plane (voxel place is the centre),
    /// else two columns of percentages along depth.
    pub fn new(channels: NonZeroU16, placement: Placement, centre: [u32; 3], size_depth: u32) -> Result<Self, CoderError> {
        let [width, height, depth] = centre;
        Ok(Self {
            channels,
            placement,
            centre: [
                NonZeroU32::new(width).ok_or(CoderError::BadLayout)?,
                NonZeroU32::new(height).ok_or(CoderError::BadLayout)?,
                check_depth(depth)?,
            ],
            size_depth: check_depth(size_depth)?,
        })
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    /// Whether the centre is a plane.
    pub const fn centre_is_plane(&self) -> bool {
        let [width, height, depth] = self.centre;
        is_plane(width.get(), height.get(), depth.get())
    }

    /// The scratch columns a decode needs: three per channel.
    pub const fn scratch_columns(&self) -> usize {
        self.channels.get() as usize * COLUMNS_PER_CHANNEL
    }

    /// Reads one burst; `scratch` needs `scratch_columns`, `states` and `changed` one per channel. A centre plane applies to every channel.
    pub fn decode<'v>(
        &self,
        centre: impl Iterator<Item = &'v Voxel>,
        size: impl Iterator<Item = &'v Voxel>,
        scratch: &mut [Column],
        states: &mut [GazeState],
        changed: &mut [bool],
    ) -> Result<(), CoderError> {
        let channels = usize::from(self.channels.get());
        require_len(scratch.len(), channels * COLUMNS_PER_CHANNEL)?;
        require_len(states.len(), channels)?;
        require_len(changed.len(), channels)?;
        let scratch = scratch.get_mut(..channels * COLUMNS_PER_CHANNEL).ok_or(CoderError::BadLayout)?;
        scratch.iter_mut().for_each(Column::clear);

        let [width, height, depth] = self.centre.map(NonZeroU32::get);
        let mut plane_centre = None;
        if self.centre_is_plane() {
            plane_centre = average_position(centre, width, height, depth);
        } else {
            for (x, z) in centre.filter_map(Voxel::live_xz) {
                if z < depth && (x as usize) < channels * CENTRE_COLUMNS as usize {
                    add_to(scratch, x as usize, self.placement, z);
                }
            }
        }
        for (x, z) in size.filter_map(Voxel::live_xz) {
            if z < self.size_depth.get() && (x as usize) < channels {
                if let Some(column) = scratch.get_mut(x as usize * COLUMNS_PER_CHANNEL + 2) {
                    column.add(self.placement, z);
                }
            }
        }

        for ((columns, state), flag) in scratch.chunks(COLUMNS_PER_CHANNEL).zip(states.iter_mut()).zip(changed.iter_mut()) {
            let [across, down, wide] = columns else { continue };
            if plane_centre.is_none() && !across.has_voxels() && !down.has_voxels() && !wide.has_voxels() {
                continue;
            }
            *flag = true;
            if let Some((x, y)) = plane_centre {
                state.x = x;
                state.y = y;
                state.commanded |= COMMANDED_X | COMMANDED_Y;
            } else {
                if across.has_voxels() {
                    state.x = across.unsigned_value(self.placement, depth);
                    state.commanded |= COMMANDED_X;
                }
                if down.has_voxels() {
                    state.y = down.unsigned_value(self.placement, depth);
                    state.commanded |= COMMANDED_Y;
                }
            }
            if wide.has_voxels() {
                state.size = wide.unsigned_value(self.placement, self.size_depth.get());
                state.commanded |= COMMANDED_SIZE;
            }
        }
        Ok(())
    }
}

/// Whether a centre of this size is a plane and not two columns.
pub(in crate::feagi_io_units) const fn is_plane(width: u32, height: u32, depth: u32) -> bool {
    depth == 1 && (width > CENTRE_COLUMNS || height > 1)
}

/// Whether a centre of one channel is two columns with percentages along depth
pub(in crate::feagi_io_units) const fn is_deep_columns(size: [u32; 3]) -> bool {
    matches!(size, [CENTRE_COLUMNS, 1, 2..=MAX_DEPTH])
}

/// The columns of the centre sit side by side: channel 0 owns columns 0 and 1, and so on
fn add_to(scratch: &mut [Column], x: usize, placement: Placement, z: u32) {
    let (channel, column) = (x / CENTRE_COLUMNS as usize, x % CENTRE_COLUMNS as usize);
    if let Some(entry) = scratch.get_mut(channel * COLUMNS_PER_CHANNEL + column) {
        entry.add(placement, z);
    }
}

/// The mean of the places of the firing voxels, each as a fraction of the way across and down.
/// The sums are in 32 bits and in the order the voxels come.
fn average_position<'v>(voxels: impl Iterator<Item = &'v Voxel>, width: u32, height: u32, depth: u32) -> Option<(f32, f32)> {
    let (mut across, mut down, mut count) = (0.0_f32, 0.0_f32, 0.0_f32);
    for voxel in voxels {
        if voxel.strength_value() == 0.0 {
            continue;
        }
        let [x, y, z] = voxel.xyz();
        if x >= width || y >= height || z >= depth {
            continue;
        }
        across += if width <= 1 { 0.0 } else { x as f32 / (width - 1) as f32 };
        down += if height <= 1 { 0.0 } else { y as f32 / (height - 1) as f32 };
        count += 1.0;
    }
    (count > 0.0).then(|| (across / count, down / count))
}
