use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::{CorticalIdentifierInner, CorticalIdentifierInnerEncoder, CorticalIdentifierInnerParseError};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;

/// Defines a specific inner cortical area identifier statically. Encoded as a u64 (first 2 bytes
/// skipped) due to Rust limitations. RNG is not used, the result is the same every time!
#[derive(Clone, Copy, PartialEq, Hash, Debug, Eq)]
pub struct CorticalIdentifierInnerEncoderDefinitive<const BYTES: u64>;

impl<const BYTES: u64> CorticalIdentifierInnerEncoder for CorticalIdentifierInnerEncoderDefinitive<BYTES> {
    const VARIES_PER_ENCODING: bool = false;
    
    type ContainedData = ();
    
    fn encode_data<RNG: CorticalIDInnerRNG>(_data: Self::ContainedData, _rng: &RNG) -> Result<CorticalIdentifierInner<Self>, CorticalIdentifierInnerParseError> {
        let bytes = BYTES;
        Ok(CorticalIdentifierInner{ bytes: u64_to_bytes(bytes), _p: Default::default() })
    }

    fn decode_data(_inner: CorticalIdentifierInner<Self>) -> Self::ContainedData {
        // nothing to get
        ()
    }

    fn validate_from_bytes(bytes: &[u8; 6]) -> Result<(), CorticalIdentifierInnerParseError> {
        // must match exactly
        let checking = u64_to_bytes(BYTES);
        if &checking == bytes {
            Ok(())
        } else {
            Err(CorticalIdentifierInnerParseError::ExpectedExactMatch)
        }
    }
}


/// Build the u64 with the 6 bytes that it can hold (the first 2 are left 0 and are unusued)
pub const fn definitive_inner_builder_from_bytes(bytes: [u8; 6]) -> u64 {
    let out = [0, 0, bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]];
    u64::from_be_bytes(out)
}

const fn u64_to_bytes(value: u64) -> [u8; 6] {
    let mut b = value.to_be_bytes();
    [b[2], b[3], b[4], b[5], b[6], b[7]] // skip the first 2
}