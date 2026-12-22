use crate::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
/// The struct that gets sent as the main request payload
pub trait FeagiRequestPayload: serde::Serialize + serde::de::DeserializeOwned {}

// Messages without any request payload fields use the unit type
impl FeagiRequestPayload for () {}

/// The struct that gets returned as a response (assuming no error, which is handled separately)
pub trait FeagiResponsePayload: serde::Serialize + serde::de::DeserializeOwned {}

// Messages without any response fields use the unit type
impl FeagiResponsePayload for () {}

//region Error
/// The error a specific message can respond with, when the request reached its responder but
/// could not be fulfilled. Errors of the channel / backend the request was sent over are
/// separate. Serialized as a plain serde enum, so it reads the same in json for every message
pub trait FeagiMessageError: Sized + core::error::Error + serde::Serialize + serde::de::DeserializeOwned {
    /// Error to return if not implemented
    const NOT_IMPLEMENTED: Self;

    /// What kind of refusal this is, for transports that tell them apart
    fn kind(&self) -> FeagiMessageErrorKind {
        FeagiMessageErrorKind::Invalid
    }

    /// A stable name of the refusal, such as `registration_depth_conflict`, for callers that act on it
    fn error_code(&self) -> Option<&'static str> {
        None
    }

    /// The items in the way, if the refusal names them
    fn conflicts(&self) -> Option<impl serde::Serialize + '_> {
        None::<()>
    }
}

/// The kind of a message error, such as an HTTP status stands for
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeagiMessageErrorKind {
    /// The request can't be done as it is
    #[default]
    Invalid,
    /// What the request is about does not exist
    NotFound,
    /// Something else is in the way
    Conflict,
    /// The brain failed to do it
    Internal,
    /// The request is not implemented
    NotImplemented,
}

/// Error of messages that define no error of their own, as they are unlikely to ever fail
#[derive(Clone, Debug, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum FeagiUnexpectedError {
    #[error("Unexpected Error")]
    UnexpectedError,
    #[error("This request is not implemented")]
    NotImplemented,
}

impl FeagiMessageError for FeagiUnexpectedError {
    const NOT_IMPLEMENTED: Self = FeagiUnexpectedError::NotImplemented;

    fn kind(&self) -> FeagiMessageErrorKind {
        match self {
            FeagiUnexpectedError::UnexpectedError => FeagiMessageErrorKind::Internal,
            FeagiUnexpectedError::NotImplemented => FeagiMessageErrorKind::NotImplemented,
        }
    }
}

//endregion

/// How the old interface wrote the reply of a call that succeeded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeagiLegacyReplyShape {
    /// As the message writes it
    AsIs,
    /// Only the value of the one field of the reply: a bare list, number, string or map
    SoleField,
    /// No body
    Empty,
    /// Without the fields of the reply that are null, for fields the old interface did not have
    WithoutNulls,
}

/// A call whose reply the old interface shaped differently. Each crate that declares routes keeps a
/// table of these for the REST server
#[derive(Clone, Copy, Debug)]
pub struct FeagiLegacyReply {
    pub method: FeagiMessageEnum,
    /// Without a leading slash. A segment that starts with `:` stands for any segment
    pub path: &'static str,
    pub shape: FeagiLegacyReplyShape,
}

/// What the old interface took as the body of a call, where the message's own body differs
#[derive(Clone, Copy, Debug)]
pub enum FeagiLegacyBody {
    /// A body that is not an object is the value of this field: a bare list or number
    BareAs(&'static str),
    /// `(old name, name of the message)`: fields that may also be sent under their old names
    Aliases(&'static [(&'static str, &'static str)]),
}

/// A call that takes an old form of its body. Each crate that declares routes keeps a table of these
/// for the REST server
#[derive(Clone, Copy, Debug)]
pub struct FeagiLegacyRequest {
    pub method: FeagiMessageEnum,
    /// As in [`FeagiLegacyReply`]
    pub path: &'static str,
    pub body: FeagiLegacyBody,
}
