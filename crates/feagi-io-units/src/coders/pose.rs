//! Pose: a joint is a Z layer of the area. Its place is the centre of the voxels of the layer,
//! weighted by their strength, and its confidence is their mean weight.

use core::num::{NonZeroU16, NonZeroU32};

use super::{check_depth, require_len, CoderError, Voxel};

/// Voxels of a joint farther than this from their centre, in units of the area, make it missing.
const CLUSTER_RADIUS: f32 = 0.15;

/// Where a joint is, from 0 to 1 across the area, and how sure the brain is.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Joint {
    pub x: f32,
    pub y: f32,
    pub confidence: f32,
}

/// The distance from the first to the last column: the size minus 1, and at least 1.
fn span(size: u32) -> f32 {
    let steps = size as f32 - 1.0;
    if steps > 1.0 {
        steps
    } else {
        1.0
    }
}

/// What a decode keeps for one joint while it reads a burst. The caller owns one per joint.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct JointScratch {
    count: u32,
    weight: f32,
    x: f32,
    y: f32,
    first_x: f32,
    first_y: f32,
    scattered: bool,
}

impl JointScratch {
    /// Takes in one voxel of the joint, in the order they arrive.
    fn add(&mut self, x: f32, y: f32, weight: f32) {
        if self.count == 0 {
            (self.first_x, self.first_y) = (x, y);
            (self.weight, self.x, self.y) = (weight, x * weight, y * weight);
        } else {
            self.weight += weight;
            self.x += x * weight;
            self.y += y * weight;
        }
        self.count = self.count.saturating_add(1);
    }

    /// Turns the sums into the centre, once every voxel is in.
    fn settle(&mut self) {
        if self.count < 2 {
            return;
        }
        if self.weight <= 0.0 {
            self.scattered = true;
        } else {
            self.x /= self.weight;
            self.y /= self.weight;
        }
    }

    /// Checks a voxel against the centre.
    fn check(&mut self, x: f32, y: f32) {
        if self.count < 2 || self.scattered {
            return;
        }
        let (dx, dy) = (x - self.x, y - self.y);
        if dx * dx + dy * dy > CLUSTER_RADIUS * CLUSTER_RADIUS {
            self.scattered = true;
        }
    }

    fn joint(&self) -> Option<Joint> {
        match self.count {
            0 => None,
            // one voxel counts as it is, also without weight
            1 => Some(Joint {
                x: self.first_x,
                y: self.first_y,
                confidence: self.weight,
            }),
            _ if self.scattered => None,
            count => Some(Joint {
                x: self.x,
                y: self.y,
                confidence: self.weight / count as f32,
            }),
        }
    }
}

/// An area of poses side by side, one per channel, with one joint per layer of depth.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PoseLayout {
    channels: NonZeroU16,
    width: NonZeroU32,
    height: NonZeroU32,
    joints: NonZeroU32,
}

impl PoseLayout {
    /// A unit's coder comes from `CheckedUnit::coder`. The voxels of all channels must fit in 32 bits.
    pub fn new(channels: NonZeroU16, width: u32, height: u32, joints: u32) -> Result<Self, CoderError> {
        let layout = Self {
            channels,
            width: NonZeroU32::new(width).ok_or(CoderError::BadLayout)?,
            height: NonZeroU32::new(height).ok_or(CoderError::BadLayout)?,
            joints: check_depth(joints)?,
        };
        u32::from(channels.get())
            .checked_mul(width)
            .and_then(|voxels| voxels.checked_mul(height))
            .and_then(|voxels| voxels.checked_mul(joints))
            .ok_or(CoderError::AreaTooLarge)?;
        Ok(layout)
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn width(&self) -> u32 {
        self.width.get()
    }

    pub const fn height(&self) -> u32 {
        self.height.get()
    }

    pub const fn joints(&self) -> u32 {
        self.joints.get()
    }

    /// The scratch columns a decode needs: none. It needs `joints` entries of `JointScratch`.
    pub const fn scratch_columns(&self) -> usize {
        0
    }

    /// The entries of `JointScratch` a decode needs: one per joint.
    pub const fn scratch_joints(&self) -> usize {
        self.joints.get() as usize
    }

    /// The joints of all channels, which `decode` writes: one per joint and channel.
    pub const fn joints_total(&self) -> usize {
        self.joints.get() as usize * self.channels.get() as usize
    }

    /// Reads one burst into the joints of the channels, the joints of a channel one after another.
    /// `voxels` must be able to start again: it is read twice per channel, first for the centres
    /// and then for the distances, and nothing is copied.
    ///
    /// A burst without any voxel changes nothing. A burst with any voxel, also one outside the
    /// area, sets every joint of every channel anew and marks every channel changed, so a burst
    /// must come in one piece. A joint is missing when no voxel is in its layer, when the weights
    /// add up to 0 or less, or when a voxel is farther than 0.15 from the centre; one voxel
    /// counts as it is. The sums are added in the order the voxels arrive.
    pub fn decode<'v, I>(&self, voxels: I, scratch: &mut [JointScratch], joints: &mut [Option<Joint>], changed: &mut [bool]) -> Result<(), CoderError>
    where
        I: Iterator<Item = &'v Voxel> + Clone,
    {
        let per_channel = self.scratch_joints();
        require_len(scratch.len(), per_channel)?;
        require_len(joints.len(), self.joints_total())?;
        require_len(changed.len(), usize::from(self.channels.get()))?;
        if voxels.clone().next().is_none() {
            return Ok(());
        }
        let width = self.width.get();
        let (x_span, y_span) = (span(width), span(self.height.get()));
        let place = |voxel: &Voxel, first_x: u32| -> Option<(usize, f32, f32, f32)> {
            let [x, y, z] = voxel.xyz();
            let column = x.checked_sub(first_x).filter(|column| *column < width)?;
            if y >= self.height.get() || z >= self.joints.get() {
                return None;
            }
            let weight = voxel.strength_value().abs().clamp(0.0, 1.0);
            Some((usize::try_from(z).ok()?, column as f32 / x_span, y as f32 / y_span, weight))
        };
        let scratch = scratch.get_mut(..per_channel).ok_or(CoderError::BadLayout)?;
        for (channel, (results, flag)) in joints
            .chunks_mut(per_channel)
            .zip(changed.iter_mut())
            .enumerate()
            .take(usize::from(self.channels.get()))
        {
            let first_x = u32::try_from(channel).unwrap_or(u32::MAX).saturating_mul(width);
            scratch.fill(JointScratch::default());
            for (joint, x, y, weight) in voxels.clone().filter_map(|voxel| place(voxel, first_x)) {
                if let Some(slot) = scratch.get_mut(joint) {
                    slot.add(x, y, weight);
                }
            }
            scratch.iter_mut().for_each(JointScratch::settle);
            for (joint, x, y, _) in voxels.clone().filter_map(|voxel| place(voxel, first_x)) {
                if let Some(slot) = scratch.get_mut(joint) {
                    slot.check(x, y);
                }
            }
            for (result, slot) in results.iter_mut().zip(scratch.iter()) {
                *result = slot.joint();
            }
            *flag = true;
        }
        Ok(())
    }
}
