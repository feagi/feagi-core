pub mod inner;

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::{CorticalIdentifierInner, CorticalIdentifierInnerEncoder, CorticalIdentifierInnerParseError};
use crate::feagi_genome::basis::cortical_area::foundation::{CorticalIdentifierFoundation, CORTICAL_TYPE_FOUNDATION_ID_BYTE};
use crate::feagi_genome::basis::cortical_area::processing::{CorticalIdentifierProcessing, CORTICAL_TYPE_PROCESSING_ID_BYTE};
use crate::feagi_genome::basis::cortical_area::sensor::{CorticalIdentifierSensor, CORTICAL_TYPE_SENSOR_ID_BYTE};
use crate::feagi_genome::basis::cortical_area::motor::{CorticalIdentifierMotor, CORTICAL_TYPE_MOTOR_ID_BYTE};
use base64::engine::general_purpose::URL_SAFE as BASE64_URL_SAFE;
use base64::Engine;
use crate::basis::feagi_id::base_64::FeagiIDBase64Error;
use crate::basis::feagi_message::feagi_message_description::FeagiFieldKind;
use crate::basis::feagi_message::feagi_message_path::configurables::FeagiMessagePathStaticElement;
use crate::basis::feagi_message::feagi_message_path::parameters::FeagiMessagePathParameterElement;
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
// TODO manual byte serialization / deserialization to enforce 8 byte limits, note that serde
// ignores #[repr(C, u8)] overrides! So when bringing this down to 8 bytes we must do so manually

/// Denotes some form of Cortical Identifier, Genuine, Faux, or Maybe (either), the outermost layer
pub trait CorticalIDType: Sized {}

//region (Genuine) Cortical Identifier

/// The real counterpart to the `FauxCorticalIdentifier`
pub type GenuineCorticalIdentifier = CorticalIdentifier;

/// Identifies a cortical area within a genome, also known as a GenuineCorticalIdentifier as it
/// is the counterpart to a `FauxCorticalIdentifier`
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq, Serialize, Deserialize)]
pub enum CorticalIdentifier {
    Foundation(CorticalIdentifierFoundation) = CORTICAL_TYPE_FOUNDATION_ID_BYTE,
    Processing(CorticalIdentifierProcessing) = CORTICAL_TYPE_PROCESSING_ID_BYTE,
    Sensor(CorticalIdentifierSensor) = CORTICAL_TYPE_SENSOR_ID_BYTE,
    Motor(CorticalIdentifierMotor) = CORTICAL_TYPE_MOTOR_ID_BYTE,
}

impl CorticalIDType for CorticalIdentifier {}

/// Writes the base64 text
impl core::fmt::Display for CorticalIdentifier {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Display::fmt(&self.to_base_64(), f)
    }
}

impl CorticalIdentifier {
    
    /// Tries to create the Cortical Identifier given the Cortical Type and the internal data
    pub fn try_new_id_from_data_and_context<CT: CorticalSubType, RNG: CorticalIDInnerRNG>(
        data: <CT::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
        rng: &RNG,
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError>
    {
        CorticalIdentifierInner::<CT::InnerCorticalIDEncoder>::try_new_cortical_identifier_from_data::<CT, RNG>(data, rng)
    }

    /// Try to init from bytes, after ensuring validity
    pub fn try_new_id_from_bytes<CT: CorticalSubType>(
        bytes: [u8; 6]
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError>
    {
        CorticalIdentifierInner::<CT::InnerCorticalIDEncoder>::try_new_cortical_identifier_from_bytes::<CT>(bytes)
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            CorticalIdentifier::Foundation(f) => CorticalIdentifier::Foundation(f.reroll_inner(rng)),
            CorticalIdentifier::Processing(p) => CorticalIdentifier::Processing(p.reroll_inner(rng)),
            CorticalIdentifier::Sensor(s) => CorticalIdentifier::Sensor(s.reroll_inner(rng)),
            CorticalIdentifier::Motor(m) => CorticalIdentifier::Motor(m.reroll_inner(rng)),
        }
    }
    
    pub fn into_faux(self) -> FauxCorticalIdentifier {
        match self {
            CorticalIdentifier::Foundation(a) => FauxCorticalIdentifier::Foundation(a),
            CorticalIdentifier::Processing(a) => FauxCorticalIdentifier::Processing(a),
            CorticalIdentifier::Sensor(a) => FauxCorticalIdentifier::Sensor(a),
            CorticalIdentifier::Motor(a) => FauxCorticalIdentifier::Motor(a),
        }
    }

    pub fn try_from_bytes(bytes: [u8; 8]) -> Result<Self, CorticalIdentifierParseError> {
        match bytes[0] {
            CORTICAL_TYPE_FOUNDATION_ID_BYTE => Ok(CorticalIdentifier::Foundation(
                CorticalIdentifierFoundation::try_from_cortical_identifier_bytes(bytes)?,
            )),
            1 => Ok(CorticalIdentifier::Processing(
                CorticalIdentifierProcessing::try_from_cortical_identifier_bytes(bytes)?,
            )),
            2 => Ok(CorticalIdentifier::Sensor(
                CorticalIdentifierSensor::try_from_cortical_identifier_bytes(bytes)?,
            )),
            3 => Ok(CorticalIdentifier::Motor(
                CorticalIdentifierMotor::try_from_cortical_identifier_bytes(bytes)?,
            )),
            err => Err(CorticalIdentifierParseError::InvalidCorticalType(err)),
        }
    }

    pub fn to_bytes(self) -> [u8; 8] {
        let mut bytes = [0u8; 8];
        match self {
            CorticalIdentifier::Foundation(foundation) => {
                bytes[0] = CORTICAL_TYPE_FOUNDATION_ID_BYTE;
                foundation.write_to_cortical_identifier_bytes(&mut bytes);
            }
            CorticalIdentifier::Processing(processing) => {
                bytes[0] = CORTICAL_TYPE_PROCESSING_ID_BYTE;
                processing.write_to_cortical_identifier_bytes(&mut bytes);
            }
            CorticalIdentifier::Sensor(sensor) => {
                bytes[0] = CORTICAL_TYPE_SENSOR_ID_BYTE;
                sensor.write_to_cortical_identifier_bytes(&mut bytes);
            }
            CorticalIdentifier::Motor(motor) => {
                bytes[0] = CORTICAL_TYPE_MOTOR_ID_BYTE;
                motor.write_to_cortical_identifier_bytes(&mut bytes);
            }
        }
        bytes
    }

    pub fn to_base_64(self) -> CorticalIdentifierBase64 {
        self.into()
    }

}

//region Base 64

/// How many bytes a [`CorticalIdentifier`] takes as padded base64 text
const TEXT_BYTE_COUNT: usize = 12;

/// Failure to parse a [`CorticalIdentifierBase64`] from text
pub type CorticalIdentifierBase64Error = FeagiIDBase64Error<CorticalIdentifierParseError>;

/// The padded URL-safe base64 text of a [`CorticalIdentifier`]. The field is private so that only
/// the canonical text of a valid identifier can be held
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CorticalIdentifierBase64([u8; TEXT_BYTE_COUNT]);

impl CorticalIdentifierBase64 {
    /// The base64 text
    pub fn as_str(&self) -> &str {
        match core::str::from_utf8(&self.0) {
            Ok(text) => text,
            Err(_) => unreachable!("base64 text is always ASCII"),
        }
    }

    /// Parses canonical padded URL-safe base64 text of a valid identifier
    pub fn try_from_str(text: &str) -> Result<Self, CorticalIdentifierBase64Error> {
        Ok(Self::from(decode_identifier(text.as_bytes())?))
    }

    pub fn to_cortical_identifier(self) -> CorticalIdentifier {
        self.into()
    }
}

/// Decodes the text into the bytes of an identifier, which must be exactly the length of one, and
/// then validates them
fn decode_identifier(text: &[u8]) -> Result<CorticalIdentifier, CorticalIdentifierBase64Error> {
    if text.len() != TEXT_BYTE_COUNT {
        return Err(FeagiIDBase64Error::WrongLength {
            actual: text.len(),
            expected: TEXT_BYTE_COUNT,
        });
    }
    let mut bytes = [0u8; 8];
    let decoded_length = BASE64_URL_SAFE
        .decode_slice(text, &mut bytes)
        .map_err(|_| FeagiIDBase64Error::InvalidEncoding)?;
    // Text of the right length can still decode to fewer bytes, if it has more padding
    if decoded_length != bytes.len() {
        return Err(FeagiIDBase64Error::InvalidEncoding);
    }
    Ok(CorticalIdentifier::try_from_bytes(bytes)?)
}

impl From<CorticalIdentifier> for CorticalIdentifierBase64 {
    fn from(identifier: CorticalIdentifier) -> Self {
        let mut text = [0u8; TEXT_BYTE_COUNT];
        match BASE64_URL_SAFE.encode_slice(identifier.to_bytes(), &mut text) {
            Ok(_) => Self(text),
            Err(_) => unreachable!("8 bytes always fit in 12 bytes of base64 text"),
        }
    }
}

impl From<CorticalIdentifierBase64> for CorticalIdentifier {
    fn from(base64: CorticalIdentifierBase64) -> Self {
        match decode_identifier(&base64.0) {
            Ok(identifier) => identifier,
            Err(_) => unreachable!("This struct always confirms validity before instantiation"),
        }
    }
}

impl core::str::FromStr for CorticalIdentifierBase64 {
    type Err = CorticalIdentifierBase64Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::try_from_str(text)
    }
}

impl<'a> TryFrom<&'a str> for CorticalIdentifierBase64 {
    type Error = CorticalIdentifierBase64Error;

    fn try_from(text: &'a str) -> Result<Self, Self::Error> {
        Self::try_from_str(text)
    }
}

impl AsRef<str> for CorticalIdentifierBase64 {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl core::fmt::Display for CorticalIdentifierBase64 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FeagiMessagePathParameterElement for CorticalIdentifierBase64 {
    const KIND: FeagiFieldKind = FeagiFieldKind::String;

    fn write_path_segment<W: core::fmt::Write>(&self, out: &mut W) -> core::fmt::Result {
        out.write_str(self.as_str())
    }
}

impl FeagiMessagePathStaticElement for CorticalIdentifierBase64 {
    fn to_str_slice(&self) -> &str {
        self.as_str()
    }
}

impl serde::Serialize for CorticalIdentifierBase64 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for CorticalIdentifierBase64 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TextVisitor;

        impl serde::de::Visitor<'_> for TextVisitor {
            type Value = CorticalIdentifierBase64;

            fn expecting(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                formatter.write_str("a padded URL-safe base64 cortical identifier")
            }

            // Borrowed and owned strings both forward here by default
            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Self::Value, E> {
                CorticalIdentifierBase64::try_from_str(text).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(TextVisitor)
    }
}

//endregion

//endregion

//region Faux Cortical Identifier

/// Used in place of the `CorticalIdentifier` in transformation / addition functions to eliminate
/// odds of collision while still having something mappings can match against
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq, Serialize, Deserialize)]
pub enum FauxCorticalIdentifier {
    // Note: Offset of 128 to maintain difference with Genuine
    Foundation(CorticalIdentifierFoundation) = 128 + 0,
    Processing(CorticalIdentifierProcessing) = 128 + 1,
    Sensor(CorticalIdentifierSensor) = 128 + 2,
    Motor(CorticalIdentifierMotor) = 128 + 3,
}

impl FauxCorticalIdentifier {
    pub fn into_genuine(self) -> CorticalIdentifier {
        match self {
            FauxCorticalIdentifier::Foundation(a) => CorticalIdentifier::Foundation(a),
            FauxCorticalIdentifier::Processing(a) => CorticalIdentifier::Processing(a),
            FauxCorticalIdentifier::Sensor(a) => CorticalIdentifier::Sensor(a),
            FauxCorticalIdentifier::Motor(a) => CorticalIdentifier::Motor(a),
        }
    }

    /// Rerolls the inner cortical ID RNG portion of the ID, keeping the same data
    pub fn reroll_inner<RNG: CorticalIDInnerRNG>(self, rng: &RNG) -> Self {
        match self {
            FauxCorticalIdentifier::Foundation(f) => FauxCorticalIdentifier::Foundation(f.reroll_inner(rng)),
            FauxCorticalIdentifier::Processing(p) => FauxCorticalIdentifier::Processing(p.reroll_inner(rng)),
            FauxCorticalIdentifier::Sensor(s) => FauxCorticalIdentifier::Sensor(s.reroll_inner(rng)),
            FauxCorticalIdentifier::Motor(m) => FauxCorticalIdentifier::Motor(m.reroll_inner(rng)),
        }
    }
}

impl CorticalIDType for FauxCorticalIdentifier {}

//endregion

//region Maybe Cortical Identifier

#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq)] // No serde explicitly, due be being 9 bytes
pub enum MaybeCorticalIdentifier {
    Genuine(CorticalIdentifier),
    Faux(FauxCorticalIdentifier),
}

impl CorticalIDType for MaybeCorticalIdentifier {}

//endregion

#[derive(Debug, thiserror::Error)]
pub enum CorticalIdentifierParseError {
    #[error("Invalid inner parameters to encode! {0}")]
    InvalidEncodingParameters(#[from] CorticalIdentifierInnerParseError),
    #[error("Decoded byte {0} corresponds to no known cortical type!")]
    InvalidCorticalType(u8),
    #[error("Decoded byte {0} corresponds to no known cortical subtype!")]
    InvalidCorticalSubtype(u8),
}
