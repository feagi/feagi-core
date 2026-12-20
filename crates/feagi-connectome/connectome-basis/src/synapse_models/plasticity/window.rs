use feagi_basis::BurstDelta;
use serde::{Deserialize, Serialize};

/// For how many bursts a fire counts for learning, the burst it happened in included
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct PlasticityWindow(u16);

impl PlasticityWindow {
    /// A neuron that never fired holds a burst index of 0, and burst indexes in use start half way. So no
    /// window may reach back that far
    pub const MAX_BURSTS: u16 = u16::MAX / 2;

    /// Only the current burst counts
    pub const SHORTEST: Self = Self(1);

    pub fn new(bursts: u16) -> Result<Self, PlasticityWindowError> {
        if bursts == 0 || bursts > Self::MAX_BURSTS {
            return Err(PlasticityWindowError { bursts });
        }
        Ok(Self(bursts))
    }

    pub fn bursts(&self) -> u16 {
        self.0
    }

    /// If a neuron that last fired this many bursts ago still counts
    #[inline]
    pub fn contains(&self, since_last_fire: &BurstDelta) -> bool {
        *since_last_fire.get_u16() < self.0
    }

    /// If a history of this many bursts, the current one included, is as long as the window. Nothing is
    /// learned before that
    #[inline]
    pub fn is_covered_by(&self, bursts_recorded: u32) -> bool {
        bursts_recorded >= u32::from(self.0)
    }
}

impl TryFrom<u16> for PlasticityWindow {
    type Error = PlasticityWindowError;

    fn try_from(bursts: u16) -> Result<Self, Self::Error> {
        Self::new(bursts)
    }
}

impl From<PlasticityWindow> for u16 {
    fn from(window: PlasticityWindow) -> Self {
        window.0
    }
}

#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
#[error("A plasticity window of {bursts} bursts is not possible, it must be from 1 to {max}!", max = PlasticityWindow::MAX_BURSTS)]
pub struct PlasticityWindowError {
    pub bursts: u16,
}

/// Which ends of a synapse fired within the plasticity window
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FiredInWindow {
    Neither,
    /// The source or the destination neuron. Learning does not set them apart
    OnlyOne,
    Both,
}

impl FiredInWindow {
    #[inline]
    pub fn new(source: bool, destination: bool) -> Self {
        match (source, destination) {
            (false, false) => Self::Neither,
            (true, true) => Self::Both,
            _ => Self::OnlyOne,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_basis::BurstIndex;

    fn bursts_ago(bursts: usize) -> BurstDelta {
        let fired = BurstIndex::default();
        let mut now = fired;
        for _ in 0..bursts {
            assert!(!now.increment_with_rollover());
        }
        BurstDelta::from_burst_indexes(&now, &fired)
    }

    #[test]
    fn a_window_holds_its_own_burst_and_no_more_than_its_length() {
        let window = PlasticityWindow::new(3).unwrap();
        assert!(window.contains(&bursts_ago(0)));
        assert!(window.contains(&bursts_ago(2)));
        assert!(!window.contains(&bursts_ago(3)));

        let only_now = PlasticityWindow::new(1).unwrap();
        assert!(only_now.contains(&bursts_ago(0)));
        assert!(!only_now.contains(&bursts_ago(1)));
    }

    #[test]
    fn the_longest_window_does_not_reach_a_neuron_that_never_fired() {
        let longest = PlasticityWindow::new(PlasticityWindow::MAX_BURSTS).unwrap();
        // Burst indexes start at the default one, so every later burst is even further from the index 0
        let since_never = *BurstIndex::default().get_u16();
        assert!(since_never >= longest.bursts());
        assert!(longest.contains(&bursts_ago(usize::from(PlasticityWindow::MAX_BURSTS) - 1)));
        assert!(!longest.contains(&bursts_ago(usize::from(PlasticityWindow::MAX_BURSTS))));
    }

    #[test]
    fn impossible_windows_are_refused() {
        assert_eq!(PlasticityWindow::new(0), Err(PlasticityWindowError { bursts: 0 }));
        assert!(PlasticityWindow::new(PlasticityWindow::MAX_BURSTS + 1).is_err());
    }

    #[test]
    fn a_window_is_covered_once_the_history_is_as_long() {
        let window = PlasticityWindow::new(4).unwrap();
        assert_eq!(
            [0, 1, 3, 4, u32::MAX].map(|bursts| window.is_covered_by(bursts)),
            [false, false, false, true, true]
        );
        assert!(PlasticityWindow::new(1).unwrap().is_covered_by(1));
    }
}
