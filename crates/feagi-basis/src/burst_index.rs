use serde::{Deserialize, Serialize};

/// Defines the burst index, the current "tick" that the burst engine is on. u32 only but
/// has a range of 2^31 as it starts from 2^31 and goes to 2^32 before looping for optimization and
/// rollover reasons
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Hash, Eq)]
pub struct BurstIndex(u32);

impl BurstIndex {
    /// Burst index starts counting at the half way point of u32
    pub const HALF_WAY: BurstIndex = BurstIndex(u32::MAX / 2);
    
    pub fn get_u32(&self) -> &u32 {
        &self.0
    }
    
    /// Increments by one. If it is about to rollover, starts over at the HALF_WAY and returns true,
    /// otherwise simply increments and returns false
    pub fn increment_with_rollover(&mut self) -> bool {
        if self.0 == u32::MAX {
            self.0 = u32::MAX / 2;
            true
        } else {
            self.0 += 1;
            false
        }
    }
}

impl Default for BurstIndex {
    fn default() -> Self {
        BurstIndex::HALF_WAY
    }
}

/// Defines some delta (number of bursts) since some event. Used more commonly in models directly
/// since we care about the time since something, not timestamps. Dependent on comparing 2
/// 'BurstIndex's. The effective range is 1 (happened previous burst) to 2^31, as the interval of
/// `BurstIndex` is also 2^31. A value of 0 indicates the current burst
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Hash, Eq, Default)]
pub struct BurstDelta(u32);

impl BurstDelta {
    pub fn from_burst_indexes(current_index: &BurstIndex, previous_activity_index: &BurstIndex) -> BurstDelta {
        // If this happens it means that a rollover happened and we didnt update these values accordingly
        debug_assert!(current_index.0 >= previous_activity_index.0, "Failed to rollover BurstDelta!");
        Self(current_index.0 - previous_activity_index.0)
    }
    
    /// Inplace variant of `from_burst_indexes`
    pub fn update_from_burst_indexes(&mut self, current_index: &BurstIndex, previous_activity_index: &BurstIndex) {
        *self = Self::from_burst_indexes(current_index, previous_activity_index);
    }

    pub fn get_u32(&self) -> &u32 {
        &self.0
    }
}
