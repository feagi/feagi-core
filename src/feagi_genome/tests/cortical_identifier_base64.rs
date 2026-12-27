use core::str::FromStr;
use crate::basis::feagi_id::base_64::FeagiIDBase64Error;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64, CorticalIdentifierParseError};

#[test]
fn text_of_another_length_is_rejected() {
    assert!(matches!(
        CorticalIdentifierBase64::from_str("AQBh"),
        Err(FeagiIDBase64Error::WrongLength { actual: 4, expected: 12 })
    ));
    assert!(matches!(
        CorticalIdentifierBase64::from_str("AQBhYmNkZWY"),
        Err(FeagiIDBase64Error::WrongLength { actual: 11, expected: 12 })
    ));
}

#[test]
fn text_that_is_not_canonical_base64_of_8_bytes_is_rejected() {
    let invalid = [
        "!!!!!!!!!!!!", // Not base64
        "AQBhYmNkZWY+", // The standard alphabet instead of the URL safe one
        "AQBhYmNkZWZ=", // Bits set past the end of the last byte
        "AQBhYmNkZQ==", // Only 7 bytes
        "AQBhYmNkZWZn", // 9 bytes
    ];
    for text in invalid {
        assert!(matches!(CorticalIdentifierBase64::from_str(text), Err(FeagiIDBase64Error::InvalidEncoding)), "{text}");
    }
}

#[test]
fn the_legacy_id_of_power_is_read_and_written_back() {
    // The legacy ID "___power"
    let text = "X19fcG93ZXI=";
    let id = CorticalIdentifierBase64::from_str(text).expect("the ID of power can be read");
    let identifier = CorticalIdentifier::from(id.clone());
    assert_eq!(identifier.to_base_64().as_str(), text);
    assert_eq!(identifier.to_bytes(), *b"___power");
    assert_eq!(CorticalIdentifier::try_from_bytes(*b"___power").unwrap(), identifier);
}

#[test]
fn text_of_an_invalid_identifier_is_rejected() {
    // [4, 0, 0, 0, 0, 0, 0, 0], as there is no cortical type 4
    assert!(matches!(
        CorticalIdentifierBase64::from_str("BAAAAAAAAAA="),
        Err(FeagiIDBase64Error::Id(CorticalIdentifierParseError::InvalidCorticalType(4)))
    ));
    // [1, 5, 0, 0, 0, 0, 0, 0], as Processing has no subtype 5
    assert!(matches!(
        CorticalIdentifierBase64::from_str("AQUAAAAAAAA="),
        Err(FeagiIDBase64Error::Id(CorticalIdentifierParseError::InvalidCorticalSubtype(5)))
    ));
}
