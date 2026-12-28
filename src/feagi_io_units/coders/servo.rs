//! Servos: a target position per channel, set directly by an absolute area or nudged by an
//! incremental area, and optionally a speed limit from a speed area.

use core::num::{NonZeroU16, NonZeroU32};

use super::percentage::Column;
use super::{check_depth, require_len, CoderError, Voxel};
use crate::feagi_io_units::coding::Placement;

/// How far one burst at full strength moves the target of an incremental area, as a fraction
/// of the whole range.
pub const DEFAULT_STEP: f32 = 0.002;

/// Where a channel starts before any voxel came.
const START_TARGET: f32 = 0.5;
/// The speed of a channel before it has had any activity.
const START_SPEED: f32 = 0.0;
/// The speed of a channel that is active while its speed area never fired: full speed.
const FULL_SPEED: f32 = 1.0;
/// Scratch columns of one channel: absolute, forward, backward, speed.
const COLUMNS_PER_CHANNEL: usize = 4;

/// What the decoder keeps of one servo channel between bursts.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ServoState {
    target: f32,
    speed: f32,
    speed_set: bool,
    step: f32,
    fired: u8,
}

const FIRED_ABSOLUTE: u8 = 1;
const FIRED_INCREMENTAL: u8 = 2;
const FIRED_SPEED: u8 = 4;

impl ServoState {
    pub const fn new() -> Self {
        Self {
            target: START_TARGET,
            speed: START_SPEED,
            speed_set: false,
            step: 0.0,
            fired: 0,
        }
    }

    /// The target position, 0 to 1. It is 0.5 until the absolute or incremental area fired for the channel, which
    /// is not a position the brain asked for.
    pub const fn target(&self) -> f32 {
        self.target
    }

    /// The speed limit, 0 to 1: the brain's only if `speed_was_set`, and then 0 allows no move. Otherwise it is 1
    /// once the channel had activity and the unit has a speed area, else 0.
    pub const fn speed(&self) -> f32 {
        self.speed
    }

    /// The absolute area fired for this channel in the last burst.
    pub const fn absolute_fired(&self) -> bool {
        self.fired & FIRED_ABSOLUTE != 0
    }

    /// The incremental area fired for this channel in the last burst.
    pub const fn incremental_fired(&self) -> bool {
        self.fired & FIRED_INCREMENTAL != 0
    }

    /// The speed area fired for this channel in the last burst.
    pub const fn speed_fired(&self) -> bool {
        self.fired & FIRED_SPEED != 0
    }

    /// The move the incremental area asked for in the last burst, not cut off at the ends of the range.
    pub const fn step(&self) -> f32 {
        self.step
    }

    /// Whether the speed area has fired at least once.
    pub const fn speed_was_set(&self) -> bool {
        self.speed_set
    }
}

impl Default for ServoState {
    fn default() -> Self {
        Self::new()
    }
}

/// The areas of a servo unit. The absolute and the incremental area limit the depth of their
/// voxels with the depth of the absolute area, as the old core does.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ServoLayout {
    channels: NonZeroU16,
    placement: Placement,
    absolute_depth: NonZeroU32,
    incremental_depth: NonZeroU32,
    speed_depth: Option<NonZeroU32>,
    step: f32,
}

impl ServoLayout {
    /// A layout with the default step. A unit's coder comes from `CheckedUnit::coder`. `speed_depth` is `None` for a unit without a speed area.
    pub fn new(
        channels: NonZeroU16,
        placement: Placement,
        absolute_depth: u32,
        incremental_depth: u32,
        speed_depth: Option<u32>,
    ) -> Result<Self, CoderError> {
        let speed_depth = match speed_depth {
            Some(depth) => Some(check_depth(depth)?),
            None => None,
        };
        Ok(Self {
            channels,
            placement,
            absolute_depth: check_depth(absolute_depth)?,
            incremental_depth: check_depth(incremental_depth)?,
            speed_depth,
            step: DEFAULT_STEP,
        })
    }

    /// The same layout with another step, which must be above 0 and at most 1.
    pub fn with_step(mut self, step: f32) -> Result<Self, CoderError> {
        if !(step.is_finite() && step > 0.0 && step <= 1.0) {
            return Err(CoderError::BadStep);
        }
        self.step = step;
        Ok(self)
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn step(&self) -> f32 {
        self.step
    }

    /// Whether the unit has a speed area.
    pub const fn has_speed_area(&self) -> bool {
        self.speed_depth.is_some()
    }

    /// The scratch columns a decode needs: four per channel.
    pub const fn scratch_columns(&self) -> usize {
        self.channels.get() as usize * COLUMNS_PER_CHANNEL
    }

    /// Reads one burst; `scratch` needs `scratch_columns`, `states` and `changed` one per channel.
    /// Absolute voxels win over incremental; speed voxels are ignored without a speed area.
    pub fn decode<'v>(
        &self,
        absolute: impl Iterator<Item = &'v Voxel>,
        incremental: impl Iterator<Item = &'v Voxel>,
        speed: impl Iterator<Item = &'v Voxel>,
        scratch: &mut [Column],
        states: &mut [ServoState],
        changed: &mut [bool],
    ) -> Result<(), CoderError> {
        let channels = usize::from(self.channels.get());
        require_len(scratch.len(), channels * COLUMNS_PER_CHANNEL)?;
        require_len(states.len(), channels)?;
        require_len(changed.len(), channels)?;
        let scratch = scratch.get_mut(..channels * COLUMNS_PER_CHANNEL).ok_or(CoderError::BadLayout)?;
        scratch.iter_mut().for_each(Column::clear);

        let limit = self.absolute_depth.get();
        for (x, z) in absolute.filter_map(Voxel::live_xz) {
            if z < limit && (x as usize) < channels {
                add_to(scratch, x as usize, 0, self.placement, z);
            }
        }
        for (x, z) in incremental.filter_map(Voxel::live_xz) {
            let channel = (x / 2) as usize;
            if z < limit && channel < channels {
                // Even columns push forward, odd columns backward
                add_to(scratch, channel, 1 + (x % 2) as usize, self.placement, z);
            }
        }
        if let Some(speed_depth) = self.speed_depth {
            for (x, z) in speed.filter_map(Voxel::live_xz) {
                if z < speed_depth.get() && (x as usize) < channels {
                    add_to(scratch, x as usize, 3, self.placement, z);
                }
            }
        }

        for ((columns, state), flag) in scratch.chunks(COLUMNS_PER_CHANNEL).zip(states.iter_mut()).zip(changed.iter_mut()) {
            let [absolute, forward, backward, speed] = columns else { continue };
            let has_incremental = forward.has_voxels() || backward.has_voxels();
            let has_speed = speed.has_voxels();
            state.step = 0.0;
            state.fired = 0;
            if absolute.has_voxels() {
                state.fired |= FIRED_ABSOLUTE;
            }
            if has_incremental {
                state.fired |= FIRED_INCREMENTAL;
            }
            if has_speed && self.speed_depth.is_some() {
                state.fired |= FIRED_SPEED;
            }
            if !absolute.has_voxels() && !has_incremental && !has_speed {
                continue;
            }
            *flag = true;
            if absolute.has_voxels() {
                state.target = absolute.unsigned_value(self.placement, self.absolute_depth.get());
            } else if has_incremental {
                let up = if forward.has_voxels() {
                    forward.unsigned_value(self.placement, self.incremental_depth.get())
                } else {
                    0.0
                };
                let down = if backward.has_voxels() {
                    backward.unsigned_value(self.placement, self.incremental_depth.get())
                } else {
                    0.0
                };
                state.step = (up - down) * self.step;
                state.target = (state.target + state.step).clamp(0.0, 1.0);
            }
            if let Some(speed_depth) = self.speed_depth {
                if has_speed {
                    state.speed_set = true;
                    state.speed = speed.unsigned_value(self.placement, speed_depth.get());
                } else if !state.speed_set {
                    state.speed = FULL_SPEED;
                }
            }
        }
        Ok(())
    }
}

fn add_to(scratch: &mut [Column], channel: usize, slot: usize, placement: Placement, z: u32) {
    if let Some(column) = scratch.get_mut(channel * COLUMNS_PER_CHANNEL + slot) {
        column.add(placement, z);
    }
}
