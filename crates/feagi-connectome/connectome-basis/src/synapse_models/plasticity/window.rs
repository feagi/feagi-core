use crate::spike_train::SpikeTrain;
use serde::{Deserialize, Serialize};

/// For how many bursts a fire counts for learning, the burst it happened in included
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct PlasticityWindow(u16);

impl PlasticityWindow {
    /// The engine keeps spike trains in whole words of 32 bursts, so the longest window takes 1,024 words per
    /// neuron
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

    /// If a neuron fired in the bursts the window holds, the newest one included
    #[inline]
    pub fn saw_fire(&self, train: SpikeTrain<'_>) -> bool {
        train.fired_within(u32::from(self.0))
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

    /// A train of the whole longest window, with a single fire that many bursts ago
    fn fired_ago(bursts: u32) -> Vec<u32> {
        let mut words = vec![0; usize::from(PlasticityWindow::MAX_BURSTS).div_ceil(32)];
        words[(bursts / 32) as usize] = 1 << (bursts % 32);
        words
    }

    fn sees(window: &PlasticityWindow, bursts: u32) -> bool {
        window.saw_fire(SpikeTrain::new(&fired_ago(bursts)))
    }

    #[test]
    fn a_window_holds_its_own_burst_and_no_more_than_its_length() {
        let window = PlasticityWindow::new(3).unwrap();
        assert!(sees(&window, 0) && sees(&window, 2) && !sees(&window, 3));

        let only_now = PlasticityWindow::new(1).unwrap();
        assert!(sees(&only_now, 0) && !sees(&only_now, 1));
    }

    #[test]
    fn the_longest_window_reaches_exactly_its_length() {
        let longest = PlasticityWindow::new(PlasticityWindow::MAX_BURSTS).unwrap();
        let length = u32::from(PlasticityWindow::MAX_BURSTS);
        assert!(sees(&longest, length - 1) && !sees(&longest, length));
        assert!(!longest.saw_fire(SpikeTrain::new(&vec![0; length.div_ceil(32) as usize])));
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
