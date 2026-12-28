//! Which bursts got lost between those whose frames arrived

use crate::feagi_agent_loop::frames::is_newer;

/// The number of the newest burst heard of, if one was
#[derive(Debug, Default)]
pub struct BurstCount(Option<u32>);

impl BurstCount {
    pub fn has_started(&self) -> bool {
        self.0.is_some()
    }

    /// Notes a frame of `burst`, and gives the number of bursts missing before it. None are before the first frame,
    /// and a late or repeated frame changes nothing
    pub fn hear(&mut self, burst: u32) -> u32 {
        match self.0 {
            Some(newest) if !is_newer(burst, newest) => 0,
            newest => {
                self.0 = Some(burst);
                newest.map_or(0, |newest| burst.wrapping_sub(newest) - 1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_bursts_are_counted_over_the_wrap_and_late_frames_change_nothing() {
        let mut count = BurstCount::default();
        assert_eq!(count.hear(u32::MAX - 1), 0);
        assert!(count.has_started());
        assert_eq!(count.hear(1), 2);
        assert_eq!(count.hear(u32::MAX), 0);
        assert_eq!(count.hear(1), 0);
        assert_eq!(count.hear(2), 0);
    }
}
