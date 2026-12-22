//! What the old interface refused in calls that do nothing

use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiMessageError, FeagiMessageErrorKind};

/// Refusals of the calls the old interface answered without doing anything, with its words
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum LegacyStubError {
    #[error("Missing 'shock' field")]
    MissingShock,
    #[error("Missing 'config' field")]
    MissingConfig,
    #[error("Reward strength is each Reward modulator's magnitude_percent; update the modulator")]
    RewardStrengthRetired,
    #[error("Punishment strength is each Reward modulator's magnitude_percent; update the modulator")]
    PunishmentStrengthRetired,
    #[error("Not yet implemented")]
    NotYetImplemented,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl FeagiMessageError for LegacyStubError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;

    fn kind(&self) -> FeagiMessageErrorKind {
        match self {
            Self::NotYetImplemented => FeagiMessageErrorKind::Internal,
            _ => FeagiMessageErrorKind::Invalid,
        }
    }
}
