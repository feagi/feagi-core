use serde::{Deserialize, Serialize};

/// How many bursts after its source fired a synapse's output arrives. The same for all synapses of a
/// mapping entry. What arrives is fixed when the source fires.
/// A fixed 8 bits, not quantized, as genome files hold it
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct SynapticDelay(u8);

impl SynapticDelay {
    /// Arrives in the next burst
    pub const SHORTEST: Self = Self(1);

    pub fn new(bursts: u8) -> Result<Self, SynapticDelayError> {
        match bursts {
            0 => Err(SynapticDelayError),
            _ => Ok(Self(bursts)),
        }
    }

    #[inline]
    pub fn bursts(&self) -> u8 {
        self.0
    }
}

impl Default for SynapticDelay {
    fn default() -> Self {
        Self::SHORTEST
    }
}

impl TryFrom<u8> for SynapticDelay {
    type Error = SynapticDelayError;

    fn try_from(bursts: u8) -> Result<Self, Self::Error> {
        Self::new(bursts)
    }
}

impl From<SynapticDelay> for u8 {
    fn from(delay: SynapticDelay) -> Self {
        delay.0
    }
}

#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
#[error("A synaptic delay of 0 bursts is not possible, the output of a synapse arrives in the next burst at the earliest!")]
pub struct SynapticDelayError;
