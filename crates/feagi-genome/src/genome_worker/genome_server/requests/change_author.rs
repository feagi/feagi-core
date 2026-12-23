//! Who asked for an edit of the genome, for the record of changes. Over REST it is the header `X-FEAGI-Agent-Id`

use core::fmt;
use serde::de::{Error, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Longest ID of an account or program
pub const MAX_CHANGE_AUTHOR_ID_BYTES: usize = 128;

/// The account or program that asked for an edit, as sent in X-FEAGI-Agent-Id. Not the name of a connected agent, which is FeagiAgentIdentifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeAuthorId(heapless::String<MAX_CHANGE_AUTHOR_ID_BYTES>);

impl ChangeAuthorId {
    /// None if it can't be an ID. Space around it is left out
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text.chars().any(char::is_control) {
            return None;
        }
        let mut id = heapless::String::new();
        id.push_str(text).ok()?;
        Some(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for ChangeAuthorId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ChangeAuthorId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text;

        impl Visitor<'_> for Text {
            type Value = ChangeAuthorId;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "an ID of 1 to {MAX_CHANGE_AUTHOR_ID_BYTES} bytes without control characters")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<ChangeAuthorId, E> {
                ChangeAuthorId::new(text).ok_or_else(|| E::invalid_value(serde::de::Unexpected::Str(text), &self))
            }
        }

        deserializer.deserialize_str(Text)
    }
}

/// [`ChangeAuthorId`] beside fields that are flattened into the payload
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeAuthor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_agent_id: Option<ChangeAuthorId>,
}
