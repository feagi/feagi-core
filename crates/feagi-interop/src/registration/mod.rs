use serde::{Deserialize, Serialize};

pub mod request;

/// A human-readable identifier that identifies a specific controller / agent instance
/// Up to 32 characters, none of `/ * $ ? #`. Empty means no name
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "heapless::String<128>")]
pub struct FeagiAgentIdentifier(heapless::String<128>);


impl FeagiAgentIdentifier {
    /// In characters
    pub const MAX_LENGTH: usize = 32;
    /// Room for that many characters of any width
    pub const MAX_BYTES: usize = Self::MAX_LENGTH * 4;

    pub fn try_new(identifier: &str) -> Result<Self, FeagiAgentIdentifierError> {
        heapless::String::try_from(identifier)
            .map_err(|_| FeagiAgentIdentifierError::TooLong)?
            .try_into()
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// If both have a name and it is the same one. Two agents without a name are two different agents
    pub fn is_same_name(&self, other: &Self) -> bool {
        !self.0.is_empty() && self == other
    }
}

impl TryFrom<heapless::String<128>> for FeagiAgentIdentifier {
    type Error = FeagiAgentIdentifierError;

    fn try_from(identifier: heapless::String<128>) -> Result<Self, Self::Error> {
        if identifier.chars().count() > Self::MAX_LENGTH {
            return Err(FeagiAgentIdentifierError::TooLong);
        }
        if identifier.bytes().any(|byte| matches!(byte, b'/' | b'*' | b'$' | b'?' | b'#')) {
            return Err(FeagiAgentIdentifierError::InvalidCharacter);
        }
        Ok(Self(identifier))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FeagiAgentIdentifierError {
    #[error("Agent identifier must be at most 32 characters")]
    TooLong,
    #[error("Agent identifier must not contain '/', '*', '$', '?', or '#'")]
    InvalidCharacter,
}

// TODO from 'static str (cant do it in const)

// TODO try from String




