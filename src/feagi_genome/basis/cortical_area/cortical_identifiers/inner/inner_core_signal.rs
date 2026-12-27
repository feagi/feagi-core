use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::{
    CorticalIdentifierInner, CorticalIdentifierInnerEncoder, CorticalIdentifierInnerParseError,
};
use serde::{Deserialize, Serialize};

/// The core areas that stand for a signal of the brain. A genome has at most one area of each
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CoreSignal {
    Death,
    Fatigue,
    Pain,
    Pleasure,
    Fear,
    Hope,
}

impl CoreSignal {
    /// Every signal
    pub const ALL: [Self; 6] = [Self::Death, Self::Fatigue, Self::Pain, Self::Pleasure, Self::Fear, Self::Hope];

    /// The inner bytes of the ID of the signal's area
    pub const fn inner_bytes(self) -> [u8; 6] {
        match self {
            Self::Death => *b"_death",
            Self::Fatigue => *b"_fatig",
            Self::Pain => *b"_pain_",
            Self::Pleasure => *b"_pleas",
            Self::Fear => *b"_fear_",
            Self::Hope => *b"_hope_",
        }
    }

    /// The signal whose area has these inner bytes, if any
    pub const fn from_inner_bytes(bytes: &[u8; 6]) -> Option<Self> {
        match bytes {
            b"_death" => Some(Self::Death),
            b"_fatig" => Some(Self::Fatigue),
            b"_pain_" => Some(Self::Pain),
            b"_pleas" => Some(Self::Pleasure),
            b"_fear_" => Some(Self::Fear),
            b"_hope_" => Some(Self::Hope),
            _ => None,
        }
    }
}

/// Encodes which [`CoreSignal`] an area stands for. RNG is not used, the result is the same every time!
#[derive(Clone, Copy, PartialEq, Hash, Debug, Eq)]
pub struct CorticalIdentifierInnerEncoderCoreSignal;

impl CorticalIdentifierInnerEncoder for CorticalIdentifierInnerEncoderCoreSignal {
    const VARIES_PER_ENCODING: bool = false;

    type ContainedData = CoreSignal;

    fn encode_data<RNG: CorticalIDInnerRNG>(
        data: Self::ContainedData,
        _rng: &RNG,
    ) -> Result<CorticalIdentifierInner<Self>, CorticalIdentifierInnerParseError> {
        Ok(CorticalIdentifierInner {
            bytes: data.inner_bytes(),
            _p: Default::default(),
        })
    }

    fn decode_data(inner: CorticalIdentifierInner<Self>) -> Self::ContainedData {
        match CoreSignal::from_inner_bytes(&inner.bytes) {
            Some(signal) => signal,
            // An inner ID is only made by `encode_data`, or from bytes that `validate_from_bytes` accepted
            None => unreachable!("the bytes were validated when the ID was made"),
        }
    }

    fn validate_from_bytes(bytes: &[u8; 6]) -> Result<(), CorticalIdentifierInnerParseError> {
        match CoreSignal::from_inner_bytes(bytes) {
            Some(_) => Ok(()),
            None => Err(CorticalIdentifierInnerParseError::ExpectedExactMatch),
        }
    }
}
