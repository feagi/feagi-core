use serde::{Deserialize, Serialize};

/// For how many bursts a fire counts for learning, the burst it happened in included.
/// A fixed 16 bits, not quantized, as genome files hold it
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_windows_are_refused() {
        assert_eq!(PlasticityWindow::new(0), Err(PlasticityWindowError { bursts: 0 }));
        assert!(PlasticityWindow::new(PlasticityWindow::MAX_BURSTS + 1).is_err());
    }
}
