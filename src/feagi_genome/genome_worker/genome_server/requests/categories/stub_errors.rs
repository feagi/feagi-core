//! What the old interface refused in calls that do nothing

use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;

/// Refusals of the calls the old interface answered without doing anything, with its words
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum LegacyStubError {
    #[error("This isn't available yet")]
    NotYetImplemented,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl FeagiMessageError for LegacyStubError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}
