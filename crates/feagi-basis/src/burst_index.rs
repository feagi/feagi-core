use serde::{Deserialize, Serialize};

/// Defines the burst index, the current "tick" that the burst engine is on. u16 only but
/// has a range of 32k as it starts from 32k and goes to 65k before looping for optimization and
/// rollover reasons
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Hash, Eq)]
pub struct BurstIndex(u16);

impl BurstIndex {
    /// Burst index starts counting at the half way point of u16
    pub const HALF_WAY: BurstIndex = BurstIndex(u16::MAX / 2);

    /// Stands for something that has not happened. Every burst that runs has at least the index
    /// [`Self::HALF_WAY`], so this is at least that many bursts ago
    pub const NEVER: BurstIndex = BurstIndex(0);

    /// How many bursts run from one rollover to the next
    const BURSTS_PER_ROUND: u16 = u16::MAX - u16::MAX / 2 + 1;

    pub fn get_u16(&self) -> &u16 {
        &self.0
    }
    
    /// Increments by one. If it is about to rollover, starts over at the HALF_WAY and returns true,
    /// otherwise simply increments and returns false
    pub fn increment_with_rollover(&mut self) -> bool {
        if self.0 == u16::MAX {
            self.0 = u16::MAX / 2;
            true
        } else {
            self.0 += 1;
            false
        }
    }

    /// Must run on every stored index when [`Self::increment_with_rollover`] gave true for the current
    /// one, so that the number of bursts between them stays right. Anything too long ago for that
    /// becomes [`Self::NEVER`]
    pub fn shift_back_after_rollover(&mut self) {
        self.0 = self.0.saturating_sub(Self::BURSTS_PER_ROUND);
    }
}

impl Default for BurstIndex {
    fn default() -> Self {
        BurstIndex::HALF_WAY
    }
}

/// Defines some delta (number of bursts) since some event. Used more commonly in models directly
/// since we care about the time since something, not timestamps. Dependent on comparing 2
/// 'BurstIndex's. The effective range is 1 (happened previous burst) to 32k, as the interval of
/// `BurstIndex` is also 32k. A value of 0 indicates the current burst
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Hash, Eq, Default)]
pub struct BurstDelta(u16);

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

    pub fn get_u16(&self) -> &u16 {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_stay_right_over_a_rollover() {
        let mut now = BurstIndex::HALF_WAY;
        while now.0 < u16::MAX - 2 {
            assert!(!now.increment_with_rollover());
        }
        let mut stored = now;
        let mut never = BurstIndex::NEVER;
        for bursts_ago in 1..=10 {
            if now.increment_with_rollover() {
                stored.shift_back_after_rollover();
                never.shift_back_after_rollover();
            }
            assert_eq!(*BurstDelta::from_burst_indexes(&now, &stored).get_u16(), bursts_ago);
            assert!(*BurstDelta::from_burst_indexes(&now, &never).get_u16() >= BurstIndex::HALF_WAY.0);
        }
        assert_eq!(never, BurstIndex::NEVER);
    }

    #[test]
    fn a_round_is_as_long_as_the_constant_says() {
        let mut now = BurstIndex::HALF_WAY;
        let mut bursts = 1;
        while !now.increment_with_rollover() {
            bursts += 1;
        }
        assert_eq!(bursts, u32::from(BurstIndex::BURSTS_PER_ROUND));
        assert_eq!(now, BurstIndex::HALF_WAY);

        // The first burst of a round is too long ago at the start of the next one
        let mut first = BurstIndex::HALF_WAY;
        first.shift_back_after_rollover();
        assert_eq!(first, BurstIndex::NEVER);
    }
}
