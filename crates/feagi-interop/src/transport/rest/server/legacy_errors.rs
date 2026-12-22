//! The old interface answered a refused request with `{"code", "message"}` and a status per kind of error. Messages here
//! answer with their own error, which this turns into that. An error that names a code or conflicts has them beside the two, as
//! `error_code` and `conflicts`. Any other error that holds data keeps it there as `error_data`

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
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<&'static str>,
    #[serde(skip_serializing_if = "ErrorConflicts::is_empty")]
    conflicts: ErrorConflicts<'a, Category>,
    /// The error as the message writes it, if it is more than its name. Callers act on what it names
    #[cfg(feature = "alloc")]
    #[serde(skip_serializing_if = "Option::is_none")]
    error_data: Option<serde_json::Value>,
}

impl<'a, Category: FeagiRequestCategory> LegacyErrorBody<'a, Category> {
    /// `response` has to hold an error
    pub(super) fn new(status: StatusCode, response: &'a Category::ResponseEnum) -> Self {
        let error_code = Category::visit_response_error(response, CodeOfError).flatten();
        let has_conflicts = Category::visit_response_error(response, HasConflicts) == Some(true);
        LegacyErrorBody {
            code: status.as_u16(),
            message: ErrorText {
                response,
                category: PhantomData,
            },
            error_code,
            conflicts: ErrorConflicts {
                response: has_conflicts.then_some(response),
                category: PhantomData,
            },
            #[cfg(feature = "alloc")]
            error_data: if error_code.is_some() || has_conflicts {
                None
            } else {
                Category::visit_response_error(response, DataOfError).flatten()
            },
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

struct CodeOfError;

impl FeagiMessageErrorVisitor for CodeOfError {
    type Output = Option<&'static str>;

    fn visit<Error: FeagiMessageError>(self, error: &Error) -> Self::Output {
        error.error_code()
    }
}

struct HasConflicts;

impl FeagiMessageErrorVisitor for HasConflicts {
    type Output = bool;

    fn visit<Error: FeagiMessageError>(self, error: &Error) -> bool {
        error.conflicts().is_some()
    }
}

/// The conflicts of the error a response holds, written from the error without needing an allocator
struct ErrorConflicts<'a, Category: FeagiRequestCategory> {
    /// None if there are no conflicts to write
    response: Option<&'a Category::ResponseEnum>,
    category: PhantomData<Category>,
}

impl<Category: FeagiRequestCategory> ErrorConflicts<'_, Category> {
    fn is_empty(&self) -> bool {
        self.response.is_none()
    }
}

impl<Category: FeagiRequestCategory> serde::Serialize for ErrorConflicts<'_, Category> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.response {
            Some(response) => {
                Category::visit_response_error(response, WriteConflicts(serializer)).unwrap_or_else(|| Err(serde::ser::Error::custom("not an error")))
            }
            None => serializer.serialize_none(),
        }
    }
}

struct WriteConflicts<S>(S);

impl<S: Serializer> FeagiMessageErrorVisitor for WriteConflicts<S> {
    type Output = Result<S::Ok, S::Error>;

    fn visit<Error: FeagiMessageError>(self, error: &Error) -> Self::Output {
        match error.conflicts() {
            Some(conflicts) => serde::Serialize::serialize(&conflicts, self.0),
            None => self.0.serialize_none(),
        }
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

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use feagi_basis::feagi_basis_proc_common::define_request_message_category;

    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    pub enum ClashError {
        Clash { areas: [u8; 2] },
        Plain,
        NotImplemented,
    }

    impl core::fmt::Display for ClashError {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("refused")
        }
    }

    impl core::error::Error for ClashError {}

    impl FeagiMessageError for ClashError {
        const NOT_IMPLEMENTED: Self = ClashError::NotImplemented;

        fn kind(&self) -> FeagiMessageErrorKind {
            FeagiMessageErrorKind::Conflict
        }

        fn error_code(&self) -> Option<&'static str> {
            matches!(self, ClashError::Clash { .. }).then_some("registration_depth_conflict")
        }

        fn conflicts(&self) -> Option<impl serde::Serialize + '_> {
            match self {
                ClashError::Clash { areas } => Some(areas),
                _ => None,
            }
        }
    }

    define_request_message_category! {
        category_name: "Clashes",
        base_path: "clashes",
        category_description: "A category whose only call refuses",
        configurables: {},
        read: {},
        create: {
            "Clash": {
                path: "clash",
                description: "Always refused",
                payload: {
                    size: u8,
                },
                response: {
                    ok: bool,
                },
                error: ClashError,
            },
        },
    }

    fn refusal(error: ClashError) -> (StatusCode, serde_json::Value) {
        let response = ClashesResponses::CreateClash(Err(error));
        let status = ClashesRequestCategory::visit_response_error(&response, StatusOfError).expect("an error");
        let body = serde_json::to_value(LegacyErrorBody::<ClashesRequestCategory>::new(status, &response)).unwrap();
        (status, body)
    }

    #[test]
    fn refusal_with_code_and_conflicts() {
        let (status, body) = refusal(ClashError::Clash { areas: [3, 4] });
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            body,
            serde_json::json!({"code": 409, "message": "refused", "error_code": "registration_depth_conflict", "conflicts": [3, 4]})
        );
        assert_eq!(refusal(ClashError::Plain).1, serde_json::json!({"code": 409, "message": "refused"}));
    }
}
