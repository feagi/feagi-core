//! Routes written by hand for bodies and answers that are files, and a gate in front of every
//! route. Whoever adds them gives a context and plain functions

use crate::transport::rest::server::form::keep_the_file;
use core::cell::Cell;
use picoserve::io::Read;
use picoserve::request::{Path, Request, RequestBody};
use picoserve::response::{IntoResponse, Response, ResponseWriter, StatusCode};
use picoserve::routing::PathRouterService;
use picoserve::url_encoded::UrlEncodedString;
use picoserve::ResponseSent;

/// A body this many times over its limit is not read to be thrown away: the connection is closed
/// without an answer
const CLOSE_ABOVE_TIMES_LIMIT: u64 = 4;
/// Read at a time
const PIECE_BYTES: usize = 64 * 1024;

thread_local! {
    /// Set to close the connection this thread serves without an answer: reading fails from then on
    pub(crate) static CLOSE_CONNECTION: Cell<bool> = const { Cell::new(false) };
}

/// What a file route answers
pub struct FileResponse {
    pub status: u16,
    pub content_type: &'static str,
    /// One more header
    pub header: Option<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// Why the server refused a body before the route saw it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRefusal {
    /// The sender didn't say how long the body is
    LengthRequired,
    TooLarge {
        limit: u32,
    },
    /// A form where none is taken, or one without a file or with another field
    FormNotSupported,
    /// The form is cut off or not a form
    FormBroken,
}

/// What a route does with the body of a request
#[derive(Debug, Clone, Copy)]
pub enum FileBody {
    /// Whatever was sent is thrown away
    Ignored,
    Taken {
        /// Most bytes taken
        most: u32,
        /// A lower limit for a body that starts with these bytes
        most_by_start: Option<(&'static [u8], u32)>,
        /// Refuse a request without a `Content-Length`
        length_required: bool,
        /// Also take the file in the field `file` of a web form
        takes_form: bool,
    },
}

/// One route. `path` starts with `/`
pub struct FileRoute<Context> {
    pub method: &'static str,
    pub path: &'static str,
    pub body: FileBody,
    /// Gets the query of the URL, still encoded, and the body
    pub handle: fn(&Context, &str, Vec<u8>) -> FileResponse,
}

impl<Context> Clone for FileRoute<Context> {
    fn clone(&self) -> Self {
        Self {
            method: self.method,
            path: self.path,
            body: self.body,
            handle: self.handle,
        }
    }
}

/// The file routes of a server and its gate
pub struct RestFiles<Context> {
    pub context: Context,
    pub routes: Vec<FileRoute<Context>>,
    /// Sees the method and path of every request first. `Some` refuses it with that answer
    pub gate: fn(&Context, &str, &str) -> Option<FileResponse>,
    /// The answer for a body the server refused
    pub refused: fn(&Context, FileRefusal) -> FileResponse,
}

impl<Context: Clone> Clone for RestFiles<Context> {
    fn clone(&self) -> Self {
        Self {
            context: self.context.clone(),
            routes: self.routes.clone(),
            gate: self.gate,
            refused: self.refused,
        }
    }
}

impl RestFiles<()> {
    /// No routes, and a gate that lets everything through
    pub fn none() -> Self {
        Self {
            context: (),
            routes: Vec::new(),
            gate: |_, _, _| None,
            refused: |_, _| FileResponse {
                status: 400,
                content_type: "text/plain",
                header: None,
                body: Vec::new(),
            },
        }
    }
}

/// Whether a body of `length` bytes is longer than `most`
fn exceeds(length: usize, most: u32) -> bool {
    length as u64 > u64::from(most)
}

/// The file of a form, held to the lower limit by its own start, as the form's first bytes say nothing about it
fn take_from_form(content_type: &str, body: &mut Vec<u8>, most_by_start: Option<(&[u8], u32)>) -> Result<(), FileRefusal> {
    keep_the_file(content_type, body)?;
    match most_by_start {
        Some((start, limit)) if body.starts_with(start) && exceeds(body.len(), limit) => Err(FileRefusal::TooLarge { limit }),
        _ => Ok(()),
    }
}

/// Takes the body as `most` and `most_by_start` allow, and reads the rest of a longer one away
/// without keeping it
async fn take_body<R: Read>(
    body: RequestBody<'_, R>,
    mut most: u32,
    most_by_start: Option<(&[u8], u32)>,
) -> Result<Result<Vec<u8>, FileRefusal>, R::Error> {
    let length = body.content_length();
    let mut reader = body.reader();
    let mut bytes = Vec::new();
    let mut piece = vec![0; PIECE_BYTES];
    let mut read_so_far = 0;
    let mut start_seen = most_by_start.is_none();
    let mut too_large = exceeds(length, most);
    while read_so_far < length {
        let read = reader.read(&mut piece).await?;
        if read == 0 {
            break;
        }
        read_so_far += read;
        if too_large {
            continue;
        }
        bytes.extend_from_slice(&piece[..read]);
        if let Some((start, lower)) = most_by_start {
            if !start_seen && bytes.len() >= start.len() {
                start_seen = true;
                if bytes.starts_with(start) {
                    most = lower;
                    too_large = exceeds(length, most);
                }
            }
        }
        if too_large {
            bytes = Vec::new();
        }
    }
    Ok(if too_large {
        Err(FileRefusal::TooLarge { limit: most })
    } else {
        Ok(bytes)
    })
}

/// The gate and the file routes, in front of `inner`
pub(crate) struct FileRouter<Context, Inner> {
    pub(crate) files: RestFiles<Context>,
    pub(crate) inner: Inner,
    /// Longest body the inner routes take
    pub(crate) most_elsewhere: u32,
}

impl<State, Context, Inner: PathRouterService<State>> PathRouterService<State> for FileRouter<Context, Inner> {
    async fn call_path_router_service<R: Read, W: ResponseWriter<Error = R::Error>>(
        &self,
        state: &State,
        current_path_parameters: (),
        path: Path<'_>,
        mut request: Request<'_, R>,
        response_writer: W,
    ) -> Result<ResponseSent, W::Error> {
        // As the generated routes see the path. One they can't read is theirs to refuse
        let mut decoded = String::new();
        for segment in path.segments() {
            let Ok(segment) = segment.try_into_string::<{ crate::transport::rest::server::server_basis::routing::MAX_PATH_SEGMENT_LEN }>() else {
                return self
                    .inner
                    .call_path_router_service(state, current_path_parameters, path, request, response_writer)
                    .await;
            };
            decoded.push('/');
            decoded.push_str(&segment);
        }

        let method = request.parts.method();
        let route = self.files.routes.iter().find(|route| route.method == method && route.path == decoded);
        let most = match route.map(|route| route.body) {
            Some(FileBody::Taken { most, .. }) => most,
            Some(FileBody::Ignored) | None => self.most_elsewhere,
        };
        let length = request.body_connection.content_length();
        let close = length as u64 > u64::from(most) * CLOSE_ABOVE_TIMES_LIMIT;
        CLOSE_CONNECTION.set(close);

        let gated = (self.files.gate)(&self.files.context, method, &decoded);
        let answer = match (gated, route) {
            (Some(refusal), _) => refusal,
            (None, None) if !close => {
                return self
                    .inner
                    .call_path_router_service(state, current_path_parameters, path, request, response_writer)
                    .await;
            }
            (None, None) => {
                return write(
                    request,
                    response_writer,
                    (self.files.refused)(&self.files.context, FileRefusal::TooLarge { limit: most }),
                )
                .await
            }
            (None, Some(route)) => match route.body {
                FileBody::Ignored => (route.handle)(&self.files.context, request.parts.query().map_or("", |query| query.0), Vec::new()),
                FileBody::Taken {
                    most,
                    most_by_start,
                    length_required,
                    takes_form,
                } => {
                    let headers = request.parts.headers();
                    let unstated = headers.get("transfer-encoding").is_some() || (length_required && headers.get("content-length").is_none());
                    // Kept, as the headers are gone once the body is read
                    let form = headers
                        .get("content-type")
                        .and_then(|value| value.as_str().ok())
                        .filter(|value| value.trim_start().to_ascii_lowercase().starts_with("multipart/"))
                        .map(String::from);
                    if unstated {
                        (self.files.refused)(&self.files.context, FileRefusal::LengthRequired)
                    } else if form.is_some() && !takes_form {
                        (self.files.refused)(&self.files.context, FileRefusal::FormNotSupported)
                    } else if close {
                        (self.files.refused)(&self.files.context, FileRefusal::TooLarge { limit: most })
                    } else {
                        match take_body(request.body_connection.body(), most, most_by_start).await? {
                            Ok(mut body) => match form.map_or(Ok(()), |content_type| take_from_form(&content_type, &mut body, most_by_start)) {
                                Ok(()) => (route.handle)(&self.files.context, request.parts.query().map_or("", |query| query.0), body),
                                Err(refusal) => (self.files.refused)(&self.files.context, refusal),
                            },
                            Err(refusal) => (self.files.refused)(&self.files.context, refusal),
                        }
                    }
                }
            },
        };
        write(request, response_writer, answer).await
    }
}

async fn write<R: Read, W: ResponseWriter<Error = R::Error>>(
    request: Request<'_, R>,
    response_writer: W,
    answer: FileResponse,
) -> Result<ResponseSent, W::Error> {
    let connection = request.body_connection.finalize().await?;
    let response = Response::new(StatusCode::new(answer.status), answer.body).with_content_type(answer.content_type);
    match answer.header {
        Some((name, value)) => response.with_header(name, value).write_to(connection, response_writer).await,
        None => response.write_to(connection, response_writer).await,
    }
}

/// The value of `name` in the query of a URL, decoded. None if the query doesn't name it, or it can't be read
pub fn query_value(query: &str, name: &str) -> Option<String> {
    let (_, value) = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(found, _)| *found == name)?;
    UrlEncodedString(value)
        .chars()
        .map(|character| character.map(|character| character.into_char()).ok())
        .collect()
}
