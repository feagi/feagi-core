//! For what a request holds but nothing reads

use serde::de::IgnoredAny;
use std::collections::BTreeMap;

/// A value nobody reads: only whether it was null
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "Option<IgnoredAny>", into = "Option<bool>")]
pub enum Unread {
    Null,
    Given,
}

impl From<Option<IgnoredAny>> for Unread {
    fn from(value: Option<IgnoredAny>) -> Self {
        match value {
            Some(IgnoredAny) => Self::Given,
            None => Self::Null,
        }
    }
}

/// Written as null or true, as the value is not kept
impl From<Unread> for Option<bool> {
    fn from(value: Unread) -> Self {
        match value {
            Unread::Given => Some(true),
            Unread::Null => None,
        }
    }
}

/// The keys of a request that are not known. Flattened into a message, it takes whatever keys are left
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct UnknownKeys(pub BTreeMap<String, Unread>);

/// What a program sends back as it read it
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum SentBack<T> {
    Readable(T),
    /// Not of the kind that is read, so not what was read
    Other(Unread),
}
