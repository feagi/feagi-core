//! The old interface answered a refused request with `{"code", "message"}` and a status per kind of error. Messages here
//! answer with their own error, which this turns into that. An error that holds data keeps it beside the two, as `error_data`

use core::marker::PhantomData;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiMessageErrorVisitor, FeagiRequestCategory};
use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiMessageError, FeagiMessageErrorKind};
use picoserve::response::StatusCode;
use serde::Serializer;

/// The status of the error it is shown
pub(super) struct StatusOfError;

impl FeagiMessageErrorVisitor for StatusOfError {
    type Output = StatusCode;

    fn visit<Error: FeagiMessageError>(self, error: &Error) -> StatusCode {
        match error.kind() {
            FeagiMessageErrorKind::Invalid => StatusCode::BAD_REQUEST,
            FeagiMessageErrorKind::NotFound => StatusCode::NOT_FOUND,
            FeagiMessageErrorKind::Conflict => StatusCode::CONFLICT,
            FeagiMessageErrorKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
            FeagiMessageErrorKind::NotImplemented => StatusCode::NOT_IMPLEMENTED,
        }
    }
}

/// The body of a refusal, as the old interface wrote it
#[derive(serde::Serialize)]
#[serde(bound = "")]
pub(super) struct LegacyErrorBody<'a, Category: FeagiRequestCategory> {
    code: u16,
    message: ErrorText<'a, Category>,
    /// The error as the message writes it, if it is more than its name. Callers act on what it names
    #[cfg(feature = "alloc")]
    #[serde(skip_serializing_if = "Option::is_none")]
    error_data: Option<serde_json::Value>,
}

impl<'a, Category: FeagiRequestCategory> LegacyErrorBody<'a, Category> {
    /// `response` has to hold an error
    pub(super) fn new(status: StatusCode, response: &'a Category::ResponseEnum) -> Self {
        LegacyErrorBody {
            code: status.as_u16(),
            message: ErrorText {
                response,
                category: PhantomData,
            },
            #[cfg(feature = "alloc")]
            error_data: Category::visit_response_error(response, DataOfError).flatten(),
        }
    }
}

/// The error it is shown, unless it is only a name
#[cfg(feature = "alloc")]
struct DataOfError;

#[cfg(feature = "alloc")]
impl FeagiMessageErrorVisitor for DataOfError {
    type Output = Option<serde_json::Value>;

    fn visit<Error: FeagiMessageError>(self, error: &Error) -> Self::Output {
        serde_json::to_value(error).ok().filter(|value| !value.is_string())
    }
}

/// The text of the error a response holds
struct ErrorText<'a, Category: FeagiRequestCategory> {
    response: &'a Category::ResponseEnum,
    category: PhantomData<Category>,
}

impl<Category: FeagiRequestCategory> serde::Serialize for ErrorText<'_, Category> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match Category::visit_response_error(self.response, IsError) {
            Some(()) => {
                Category::visit_response_error(self.response, WriteText(serializer)).unwrap_or_else(|| Err(serde::ser::Error::custom("not an error")))
            }
            None => serializer.serialize_str(""),
        }
    }
}

/// Tells an error from a response without one, as the serializer can be given away only once
struct IsError;

impl FeagiMessageErrorVisitor for IsError {
    type Output = ();

    fn visit<Error: FeagiMessageError>(self, _error: &Error) {}
}

/// Writes the text of the error it is shown, without needing an allocator
struct WriteText<S>(S);

impl<S: Serializer> FeagiMessageErrorVisitor for WriteText<S> {
    type Output = Result<S::Ok, S::Error>;

    fn visit<Error: FeagiMessageError>(self, error: &Error) -> Self::Output {
        self.0.collect_str(error)
    }
}
