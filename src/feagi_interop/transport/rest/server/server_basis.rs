//! Systems (largely) common to both STD and Embassy

use crate::basis::feagi_message::request::feagi_request_message_grouping::FeagiRequestCategoryGroup;
use crate::basis::parallelism::feagi_channel::request_response_channel::FeagiRequestResponseChannelBackend;
use routing::{FeagiRestGroupRouter, RestCategoryRoutes};
use crate::basis::feagi_message::request::feagi_request_descriptor::{FeagiMessageEnum, FeagiRequestMessageDescriptor};
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiRequestCategory, FeagiRequestPayloadDecoder};
use crate::basis::feagi_message::request::feagi_request_message_grouping::{NMDes, NNull};
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
pub use picoserve::url_encoded::UrlEncodedString;
use serde::de::DeserializeOwned;

/// The routes serving every category of `Group`, paired with their configurables
pub type GroupRestRoutes<Group, Channels> = <Group as FeagiRequestCategoryGroup<Channels>>::NestedCategories;

/// Request read buffer, for the request line, the headers and a body that fits beside them. With an
/// allocator a server can be told to take longer bodies. Response bodies are written from their static slices.
pub const HTTP_BUFFER_LEN: usize = 2048; // TODO this needs to be not const, different devices may want different buffers

/// Builds a REST server worker. Implemented once per backend (std threads, embassy), each also
/// implementing `FeagiWorkerBuilder` for its spawner. Backend specific settings are set on the
/// implementing struct after construction
pub trait RestServerWorkerBuilder<Channels: FeagiRequestResponseChannelBackend>: Sized {
    /// Creates a builder that will serve on `socket_address`, with backend defaults for
    /// everything else
    fn new(socket_address: core::net::SocketAddr) -> Self;
}

/// One slot of a server: waits for `accept`, serves the connection it gives to its end, and waits again.
/// Returns when `accept` gives none. A server polls a fixed number of these together, each on its own socket
/// and with the timer of its platform
pub(in crate::feagi_interop) async fn serve_slot<Runtime, Router, Socket, Timer>(
    router: &picoserve::Router<Router>,
    config: &picoserve::Config,
    timer: Timer,
    mut accept: impl AsyncFnMut() -> Option<Socket>,
) where
    Router: picoserve::routing::PathRouter,
    Socket: picoserve::io::Socket<Runtime>,
    Timer: picoserve::time::Timer<Runtime> + Clone,
{
    while let Some(socket) = accept().await {
        let mut http_buffer = [0u8; HTTP_BUFFER_LEN];
        // One failed request does not stop the server
        let _ = picoserve::Server::custom(router, timer.clone(), config, &mut http_buffer).serve(socket).await;
    }
}

//region Forms of requests and replies

/// Space for unescaping strings while parsing a json body without an allocator
#[cfg(not(feature = "alloc"))]
const JSON_UNESCAPE_BUFFER_LEN: usize = 256;

/// What a request to a call sent
#[derive(Clone, Copy)]
pub struct SentRequest<'a> {
    pub method: FeagiMessageEnum,
    /// The URL query, empty if there is none
    pub query: UrlEncodedString<'a>,
    /// None if no body was sent. The body of a Read message is not taken
    pub body: Option<&'a [u8]>,
    /// What the sender says the body is. None without a body, and without an allocator
    pub content_type: Option<&'a str>,
}

impl SentRequest<'_> {
    /// None if the URL query is not a `Typed`
    pub fn query_as<Typed: DeserializeOwned>(&self) -> Option<Typed> {
        picoserve::url_encoded::deserialize_form(self.query).ok()
    }

    /// None if no body was sent, or it is not a `Typed` in json
    pub fn body_as<Typed: DeserializeOwned>(&self) -> Option<Typed> {
        let body = self.body?;
        #[cfg(feature = "alloc")]
        return serde_json::from_slice(body).ok();
        // Can't parse flattened payloads, or any other whose fields aren't known ahead
        #[cfg(not(feature = "alloc"))]
        serde_json_core::from_slice_escaped(body, &mut [0; JSON_UNESCAPE_BUFFER_LEN]).ok().map(|(typed, _)| typed)
    }

    /// The payload of a call that was sent none. Only succeeds for `()`
    pub fn nothing<Payload: DeserializeOwned>() -> Option<Payload> {
        Payload::deserialize(serde::de::value::UnitDeserializer::<serde::de::value::Error>::new()).ok()
    }
}

/// Read messages take their payload from the URL query, all others from a json body
impl FeagiRequestPayloadDecoder for SentRequest<'_> {
    fn decode_payload<Payload: DeserializeOwned>(self) -> Option<Payload> {
        if self.method == FeagiMessageEnum::Read {
            self.query_as().or_else(Self::nothing)
        } else if self.body.is_none() {
            Self::nothing()
        } else {
            self.body_as()
        }
    }
}

/// Why a request was not made
pub enum ReadError<Response> {
    Unreadable,
    /// Answered like a refusal of the core
    Refused(Response),
    /// Answered with this status and JSON body, for what only the reader of a request knows to refuse
    Answered(u16, &'static str),
}

/// How a successful reply is written
pub enum RestReply<Response> {
    AsMessage(Response),
    /// This json
    #[cfg(feature = "alloc")]
    Body(alloc::string::String),
    /// These bytes, of this content type, what a saved file is to be called, and one more header
    #[cfg(feature = "alloc")]
    File { content_type: &'static str, file_name: Option<&'static str>, header: Option<(&'static str, alloc::string::String)>, bytes: alloc::vec::Vec<u8> },
}

/// How the calls of a category are read and written
pub trait RestForm<Category: FeagiRequestCategory> {
    /// May wait, for what the call leaves out and FEAGI has to be asked for
    async fn read(&self, call: Category::PathMatch, sent: SentRequest<'_>) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>>;
    fn write(response: Category::ResponseEnum) -> RestReply<Category::ResponseEnum>;

    /// For a call whose body is a file: the longest one taken, in place of the server's limit, and the JSON body that
    /// refuses a longer one with status 413. Without an allocator the buffer stays the limit
    fn body_limit(_call: &Category::PathMatch) -> Option<(usize, &'static str)> {
        None
    }
}

/// Requests and replies as the messages say, and a refusal as its error with status 400. The default of the REST server
pub struct AsMessages;

impl<Category: FeagiRequestCategory> RestForm<Category> for AsMessages {
    async fn read(&self, call: Category::PathMatch, sent: SentRequest<'_>) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>> {
        Category::decode_request(call, sent).ok_or(ReadError::Unreadable)
    }

    fn write(response: Category::ResponseEnum) -> RestReply<Category::ResponseEnum> {
        RestReply::AsMessage(response)
    }
}

//endregion

//region Refusals by the server

/// What a server refuses of a category's requests without asking its worker. One value serves a whole server, with an
/// implementation for every category of its group. A refusal is a status and a JSON body
pub trait RestRefusals<Category: FeagiRequestCategory> {
    /// For a category whose replies can take long: what refuses its requests while `MAX_SLOW_AT_ONCE` slow ones hold a
    /// connection. Asked before the body is read. None for a category that answers at once
    fn when_crowded(&self) -> Option<(u16, &'static str)> {
        None
    }

    /// What refuses this request. Asked once it is read, just before it would be sent on
    fn refuse(&self, _method: FeagiMessageEnum, _request: &Category::RequestEnum) -> Option<(u16, &'static str)> {
        None
    }
}

/// Refuses nothing. The default of the REST server
pub struct NothingRefused;

impl<Category: FeagiRequestCategory> RestRefusals<Category> for NothingRefused {}

//endregion

//region Refusals

/// What a refused request is answered with
pub enum Refusal {
    /// The message's error, as it serializes
    AsMessage { status: u16 },
    /// This json
    #[cfg(feature = "alloc")]
    Json { status: u16, body: alloc::string::String },
}

/// How a server writes one type of error. If one is missing, it doesn't compile
pub trait WriteRefusal<Error: FeagiMessageError> {
    fn write(error: &Error) -> Refusal;
}

impl<Error: FeagiMessageError> WriteRefusal<Error> for AsMessages {
    fn write(_error: &Error) -> Refusal {
        // TODO per error status codes
        Refusal::AsMessage { status: 400 }
    }
}

/// Finds which message of `Category` a response is of, to have `Writer` write its error. Implemented for the
/// `NMDes` chain of the category
pub trait MessageRefusals<Category: FeagiRequestCategory, Writer> {
    /// Gives the response back too, as it is written from there
    fn refusal(response: Category::ResponseEnum) -> (Refusal, Category::ResponseEnum);
}

impl<Category: FeagiRequestCategory, Writer> MessageRefusals<Category, Writer> for NNull {
    fn refusal(response: Category::ResponseEnum) -> (Refusal, Category::ResponseEnum) {
        // No message has this response, so it holds no error
        (Refusal::AsMessage { status: 400 }, response)
    }
}

impl<Category, Writer, Head, Tail> MessageRefusals<Category, Writer> for NMDes<Head, Tail>
where
    Category: FeagiRequestCategory,
    Head: FeagiRequestMessageDescriptor<Category = Category>,
    Writer: WriteRefusal<Head::ResponseError>,
    Tail: MessageRefusals<Category, Writer>,
{
    fn refusal(response: Category::ResponseEnum) -> (Refusal, Category::ResponseEnum) {
        match Head::try_from_category_response(response) {
            Ok(Err(error)) => (Writer::write(&error), Head::into_category_response(Err(error))),
            Ok(Ok(payload)) => Tail::refusal(Head::into_category_response(Ok(payload))),
            Err(other) => Tail::refusal(other),
        }
    }
}

//endregion

/// Builds the router of the server: an endpoint for every message of every category in
/// `routes`, plus the predefined routes enabled by crate features. `open_api_json` is the
/// document served at `OPEN_API_JSON_PATH`, built with `feagi_open_api_json!`. Without one, that
/// path is answered with 404
pub(in crate::feagi_interop) fn build_router_with_routes<Forms, Refusals, Routes: RestCategoryRoutes<Forms, Refusals>>(
    forms: Forms,
    routes: Routes,
    refusals: Refusals,
    max_body_len: Option<usize>,
    #[cfg(feature = "rest_open_api")] open_api_json: Option<&'static str>,
) -> picoserve::Router<impl picoserve::routing::PathRouter> {
    let router = picoserve::Router::from_service(FeagiRestGroupRouter::new(forms, routes, refusals, max_body_len));

    // OpenAPI / Swagger
    #[cfg(feature = "rest_open_api")]
    let router = {
        use super::open_api_builder::OPEN_API_JSON_PATH;
        use picoserve::routing::get_service;

        let router = router.route(OPEN_API_JSON_PATH, get_service(OpenApiDocumentService { open_api_json }));

        // Serves the Swagger UI page and the CSS and JS files it loads beside that page.
        #[cfg(feature = "rest_swagger_ui")]
        let router = {
            use picoserve::response::{File, StatusCode};
            use picoserve::routing::get;

            pub const HTML: &str = include_str!("../../../resources_swagger/feagi-server.html");
            pub const CSS: &[u8] = include_bytes!("../../../resources_swagger/swagger-ui.css");
            pub const JS: &[u8] = include_bytes!("../../../resources_swagger/swagger-ui-bundle.js");

            // TODO CDN link on our cloud for deployments where we cannot fit the above data in the library

            const SWAGGER_FOLDER_PATH: &str = "/swagger-ui/";
            const SWAGGER_CSS_PATH: &str = "/swagger-ui/swagger-ui.css";
            const SWAGGER_JS_PATH: &str = "/swagger-ui/swagger-ui-bundle.js";

            router
                // The root and the folder of the page, as the old interface had them
                .route("/", get(|| async { (StatusCode::PERMANENT_REDIRECT, ("Location", SWAGGER_FOLDER_PATH), "") }))
                .route(SWAGGER_FOLDER_PATH, get_service(File::html(HTML)))
                .route(SWAGGER_HTML_PATH, get_service(File::html(HTML)))
                .route(SWAGGER_CSS_PATH, get_service(File::with_content_type(File::MIME_CSS, CSS)))
                .route(SWAGGER_JS_PATH, get_service(File::with_content_type(File::MIME_JS, JS)))
        };

        router
    };

    router
}

/// Where the server shows its API documentation page
#[cfg(feature = "rest_swagger_ui")]
pub const SWAGGER_HTML_PATH: &str = "/swagger-ui/feagi-server.html";

/// Answers with the OpenAPI document it holds, or 404 if it holds none
#[cfg(feature = "rest_open_api")]
struct OpenApiDocumentService {
    open_api_json: Option<&'static str>,
}

#[cfg(feature = "rest_open_api")]
impl<State, PathParameters> picoserve::routing::RequestHandlerService<State, PathParameters> for OpenApiDocumentService {
    async fn call_request_handler_service<R: picoserve::io::Read, W: picoserve::response::ResponseWriter<Error = R::Error>>(
        &self,
        _state: &State,
        _path_parameters: PathParameters,
        request: picoserve::request::Request<'_, R>,
        response_writer: W,
    ) -> Result<picoserve::ResponseSent, W::Error> {
        use picoserve::response::{IntoResponse, Response, StatusCode};

        let connection = request.body_connection.finalize().await?;
        match self.open_api_json {
            Some(open_api_json) => Response::ok(open_api_json).with_content_type("application/json").write_to(connection, response_writer).await,
            None => (StatusCode::NOT_FOUND, "No OpenAPI document was given to this server\r\n").write_to(connection, response_writer).await,
        }
    }
}

/// Routes requests to the message they are for, sends them through the message's category
/// channel, and writes back the response
///
/// A message is matched by its path and its REST method together, so messages of different
/// methods may share a path. The server's `Forms` says how a request is read and a reply is written. By default,
/// `AsMessages`: Read messages take their payload from the URL query, all others from a json body, and responses are
/// json: the response payload on success, or the message's error
pub mod routing {
    use crate::basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
    use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiRequestCategory};
    use crate::basis::feagi_message::request::feagi_request_message_grouping::{FeagiConfiguredCategoryRequester, NCat, NNull};
    use crate::basis::parallelism::feagi_channel::request_response_channel::FeagiRequestResponseChannelBackend;
    use picoserve::io::Read;
    use picoserve::request::{Path, Request};
    use picoserve::response::{IntoResponse, Json, ResponseWriter, StatusCode};
    use picoserve::routing::PathRouterService;
    use picoserve::ResponseSent;
    use super::{AsMessages, MessageRefusals, NothingRefused, ReadError, Refusal, RestForm, RestRefusals, RestReply, SentRequest};
    use core::cell::Cell;
    /// Most segments a request path may have. Longer paths are answered with 404
    pub const MAX_PATH_SEGMENTS: usize = 16;
    /// Longest a decoded path segment may be. Paths with longer segments are answered with 404
    pub const MAX_PATH_SEGMENT_LEN: usize = 128;

    /// The REST method of a message
    pub const fn http_method(method: FeagiMessageEnum) -> &'static str {
        match method {
            FeagiMessageEnum::Read => "GET",
            FeagiMessageEnum::Create => "POST",
            FeagiMessageEnum::Edit => "PUT",
            FeagiMessageEnum::Delete => "DELETE",
            FeagiMessageEnum::Patch => "PATCH",
        }
    }

    /// The message method a REST method is for, or `None` if no message uses it
    pub fn message_method(http_method: &str) -> Option<FeagiMessageEnum> {
        match http_method {
            "GET" => Some(FeagiMessageEnum::Read),
            "POST" => Some(FeagiMessageEnum::Create),
            "PUT" => Some(FeagiMessageEnum::Edit),
            "DELETE" => Some(FeagiMessageEnum::Delete),
            "PATCH" => Some(FeagiMessageEnum::Patch),
            _ => None,
        }
    }

    /// Whether a route handled a request, or gives it back for the next route to try
    pub enum RouteOutcome<'r, R: Read, W: ResponseWriter> {
        Handled(Result<ResponseSent, W::Error>),
        NotHandled { request: Request<'r, R>, response_writer: W },
    }

    //region Group

    /// How many requests of slow categories hold a connection at once: one that runs and one that waits. The
    /// others stay free for requests that are answered at once
    pub const MAX_SLOW_AT_ONCE: usize = 2;

    /// One of the `MAX_SLOW_AT_ONCE` places, given back when dropped, also with a connection that is given up
    struct SlowPlace<'a>(&'a Cell<usize>);

    impl<'a> SlowPlace<'a> {
        fn take(taken: &'a Cell<usize>) -> Option<Self> {
            (taken.get() < MAX_SLOW_AT_ONCE).then(|| {
                taken.set(taken.get() + 1);
                SlowPlace(taken)
            })
        }
    }

    impl Drop for SlowPlace<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    /// The `PathRouterService` serving every message of every category of a group
    pub struct FeagiRestGroupRouter<Routes, Forms = AsMessages, Refusals = NothingRefused> {
        forms: Forms,
        routes: Routes,
        refusals: Refusals,
        max_body_len: Option<usize>,
        /// Places taken by requests of slow categories. All connections are served on one thread
        slow_requests: Cell<usize>,
    }

    impl<Forms, Refusals, Routes: RestCategoryRoutes<Forms, Refusals>> FeagiRestGroupRouter<Routes, Forms, Refusals> {
        /// `max_body_len` is the longest body that is taken, in bytes. With none, a body has to fit the
        /// request buffer, as it always has to without an allocator
        pub fn new(forms: Forms, routes: Routes, refusals: Refusals, max_body_len: Option<usize>) -> Self {
            FeagiRestGroupRouter { forms, routes, refusals, max_body_len, slow_requests: Cell::new(0) }
        }
    }

    impl<State, Forms, Refusals, Routes: RestCategoryRoutes<Forms, Refusals>> PathRouterService<State>
        for FeagiRestGroupRouter<Routes, Forms, Refusals>
    {
        async fn call_path_router_service<R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            _state: &State,
            _current_path_parameters: (),
            path: Path<'_>,
            request: Request<'_, R>,
            response_writer: W,
        ) -> Result<ResponseSent, W::Error> {
            // Decoded once, then matched against every message path
            let mut decoded_segments = heapless::Vec::<heapless::String<MAX_PATH_SEGMENT_LEN>, MAX_PATH_SEGMENTS>::new();
            for segment in path.segments() {
                let Ok(segment) = segment.try_into_string::<MAX_PATH_SEGMENT_LEN>() else {
                    return write_status(request, response_writer, StatusCode::NOT_FOUND, "Not Found").await;
                };
                if decoded_segments.push(segment).is_err() {
                    return write_status(request, response_writer, StatusCode::NOT_FOUND, "Not Found").await;
                }
            }
            let segments: heapless::Vec<&str, MAX_PATH_SEGMENTS> = decoded_segments.iter().map(|segment| segment.as_str()).collect();

            let method = message_method(request.parts.method());
            match self.routes.try_handle(&self.forms, &segments, method, &self.refusals, self.max_body_len, &self.slow_requests, request, response_writer).await {
                RouteOutcome::Handled(result) => result,
                // Only on a miss: was it the method, or the path
                RouteOutcome::NotHandled { request, response_writer } if self.routes.any_path_matches(&segments) => {
                    write_status(request, response_writer, StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed").await
                }
                RouteOutcome::NotHandled { request, response_writer } => write_status(request, response_writer, StatusCode::NOT_FOUND, "Not Found").await,
            }
        }
    }

    //endregion

    //region Category

    /// Tries the categories in turn. Implemented for the `NCat` chain of a group's
    /// `FeagiConfiguredCategoryRequester`s
    pub trait RestCategoryRoutes<Forms = AsMessages, Refusals = NothingRefused> {
        /// Handles the request with the message of `method` at `segments`, if there is one. Each
        /// category finds its message with its generated path matcher, and only the category
        /// that matches awaits anything, so futures nest once per category rather than once per
        /// message
        async fn try_handle<'r, R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            forms: &Forms,
            segments: &[&str],
            method: Option<FeagiMessageEnum>,
            refusals: &Refusals,
            max_body_len: Option<usize>,
            slow_requests: &Cell<usize>,
            request: Request<'r, R>,
            response_writer: W,
        ) -> RouteOutcome<'r, R, W>;

        /// Whether any message, of any method, is at `segments`
        fn any_path_matches(&self, segments: &[&str]) -> bool;
    }

    impl<Forms, Refusals> RestCategoryRoutes<Forms, Refusals> for NNull {
        async fn try_handle<'r, R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            _forms: &Forms,
            _segments: &[&str],
            _method: Option<FeagiMessageEnum>,
            _refusals: &Refusals,
            _max_body_len: Option<usize>,
            _slow_requests: &Cell<usize>,
            request: Request<'r, R>,
            response_writer: W,
        ) -> RouteOutcome<'r, R, W> {
            RouteOutcome::NotHandled { request, response_writer }
        }

        fn any_path_matches(&self, _segments: &[&str]) -> bool {
            false
        }
    }

    impl<Category, Channels, Tail, Forms, Refusals> RestCategoryRoutes<Forms, Refusals> for NCat<FeagiConfiguredCategoryRequester<Category, Channels>, Tail>
    where
        Category: FeagiRequestCategory,
        Channels: FeagiRequestResponseChannelBackend,
        FeagiCategoryRequester<Category, Channels>: Clone,
        Category::NestedMessageDescriptors: MessageRefusals<Category, Forms>,
        Forms: RestForm<Category>,
        Refusals: RestRefusals<Category>,
        Tail: RestCategoryRoutes<Forms, Refusals>,
    {
        async fn try_handle<'r, R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            forms: &Forms,
            segments: &[&str],
            method: Option<FeagiMessageEnum>,
            refusals: &Refusals,
            max_body_len: Option<usize>,
            slow_requests: &Cell<usize>,
            request: Request<'r, R>,
            response_writer: W,
        ) -> RouteOutcome<'r, R, W> {
            let path_match = method.and_then(|method| Category::match_message_path(self.head.configurables, method, segments));
            match (path_match, method) {
                (Some(path_match), Some(method)) => {
                    RouteOutcome::Handled(respond_to_message(forms, &self.head.requester, path_match, method, refusals, max_body_len, slow_requests, request, response_writer).await)
                }
                // Categories may share a base path, so the rest are still tried
                _ => self.tail.try_handle(forms, segments, method, refusals, max_body_len, slow_requests, request, response_writer).await,
            }
        }

        fn any_path_matches(&self, segments: &[&str]) -> bool {
            Category::message_path_exists(self.head.configurables, segments) || self.tail.any_path_matches(segments)
        }
    }

    //endregion

    //region Message

    /// Decodes the matched message's payload from the request, sends the request through the
    /// category channel, and writes back the response
    async fn respond_to_message<Category, Channels, Forms, Refusals, R, W>(
        forms: &Forms,
        requester: &FeagiCategoryRequester<Category, Channels>,
        path_match: Category::PathMatch,
        method: FeagiMessageEnum,
        refusals: &Refusals,
        max_body_len: Option<usize>,
        slow_requests: &Cell<usize>,
        mut request: Request<'_, R>,
        response_writer: W,
    ) -> Result<ResponseSent, W::Error>
    where
        Category: FeagiRequestCategory,
        Channels: FeagiRequestResponseChannelBackend,
        FeagiCategoryRequester<Category, Channels>: Clone,
        Category::NestedMessageDescriptors: MessageRefusals<Category, Forms>,
        Forms: RestForm<Category>,
        Refusals: RestRefusals<Category>,
        R: Read,
        W: ResponseWriter<Error = R::Error>,
    {
        // Refused before anything is read. Without an allocator the buffer is the limit, so this is not used
        #[cfg(feature = "alloc")]
        let body_limit = Forms::body_limit(&path_match);
        #[cfg(feature = "alloc")]
        let max_body_len = body_limit.map(|(most, _)| most).or(max_body_len);
        #[cfg(feature = "alloc")]
        if max_body_len.is_some_and(|most| request.body_connection.content_length() > most) {
            return match body_limit {
                Some((_, body)) => {
                    picoserve::response::Response::new(StatusCode::PAYLOAD_TOO_LARGE, body)
                        .with_content_type("application/json")
                        .write_to(request.body_connection.finalize().await?, response_writer)
                        .await
                }
                None => write_status(request, response_writer, StatusCode::PAYLOAD_TOO_LARGE, "Payload Too Large").await,
            };
        }
        #[cfg(not(feature = "alloc"))]
        let _ = max_body_len;
        // Held until the reply is written. Refused before the body is read
        let _place = match refusals.when_crowded() {
            None => None,
            Some((status, body)) => match SlowPlace::take(slow_requests) {
                Some(place) => Some(place),
                None => {
                    return picoserve::response::Response::new(StatusCode::new(status), body)
                        .with_content_type("application/json")
                        .write_to(request.body_connection.finalize().await?, response_writer)
                        .await;
                }
            },
        };
        let read = if method == FeagiMessageEnum::Read || request.body_connection.content_length() == 0 {
            Some(forms.read(path_match, SentRequest { method, query: request.parts.query().unwrap_or_default(), body: None, content_type: None }).await)
        } else {
            // A body too long for the request buffer is read into this. It is freed once the message is made from it
            #[cfg(feature = "alloc")]
            let mut long_body = alloc::vec::Vec::new();
            // Kept, as the headers are gone once the body is read
            #[cfg(feature = "alloc")]
            let content_type =
                request.parts.headers().get("content-type").and_then(|value| value.as_str().ok()).map(alloc::string::String::from);
            #[cfg(feature = "alloc")]
            let content_type = content_type.as_deref();
            #[cfg(not(feature = "alloc"))]
            let content_type = None;
            let body = request.body_connection.body();
            #[cfg(feature = "alloc")]
            let body = if max_body_len.is_some() && !body.entire_body_fits_into_buffer() {
                long_body.resize(body.content_length(), 0);
                body.reader().read_exact(&mut long_body).await.ok().map(|()| long_body.as_slice())
            } else {
                body.read_all().await.ok().map(|body| &*body)
            };
            #[cfg(not(feature = "alloc"))]
            let body = body.read_all().await.ok().map(|body| &*body);
            match body {
                Some(body) => Some(forms.read(path_match, SentRequest { method, query: request.parts.query().unwrap_or_default(), body: Some(body), content_type }).await),
                None => None,
            }
        };
        // Asked here, after a body that may have taken long, so that what refuses is what holds now
        let refused = match &read {
            Some(Ok(category_request)) => refusals.refuse(method, category_request),
            _ => None,
        };
        if let Some((status, body)) = refused {
            return picoserve::response::Response::new(StatusCode::new(status), body)
                .with_content_type("application/json")
                .write_to(request.body_connection.finalize().await?, response_writer)
                .await;
        }
        let response = match read {
            // A clone has its own reply channel, so concurrent requests to the same category do not
            // share one
            Some(Ok(category_request)) => requester.clone().make_request(category_request).await,
            Some(Err(ReadError::Refused(response))) => Ok(response),
            Some(Err(ReadError::Answered(status, body))) => {
                return picoserve::response::Response::new(StatusCode::new(status), body)
                    .with_content_type("application/json")
                    .write_to(request.body_connection.finalize().await?, response_writer)
                    .await;
            }
            Some(Err(ReadError::Unreadable)) | None => {
                return write_status(request, response_writer, StatusCode::BAD_REQUEST, "Request payload could not be parsed").await;
            }
        };

        let connection = request.body_connection.finalize().await?;
        match response {
            Ok(response) if Category::response_is_error(&response) => {
                match <Category::NestedMessageDescriptors as MessageRefusals<Category, Forms>>::refusal(response) {
                    // By reference: picoserve's writer holds its value several times over, and a
                    // response is large. By value each connection needed this much more stack
                    (Refusal::AsMessage { status }, response) => {
                        Json(&response)
                            .into_response()
                            .with_status_code(StatusCode::new(status))
                            .write_to(connection, response_writer)
                            .await
                    }
                    #[cfg(feature = "alloc")]
                    (Refusal::Json { status, body }, _) => {
                        picoserve::response::Response::new(StatusCode::new(status), body.as_str())
                            .with_content_type("application/json")
                            .write_to(connection, response_writer)
                            .await
                    }
                }
            }
            Ok(response) => match Forms::write(response) {
                RestReply::AsMessage(response) => Json(&response).write_to(connection, response_writer).await,
                #[cfg(feature = "alloc")]
                RestReply::Body(body) => picoserve::response::Response::ok(body.as_str()).with_content_type("application/json").write_to(connection, response_writer).await,
                #[cfg(feature = "alloc")]
                RestReply::File { content_type, file_name, header, bytes } => {
                    let file = picoserve::response::Response::ok(bytes.as_slice())
                        .with_content_type(content_type)
                        .with_headers(header.as_ref().map(|(name, value)| (*name, value.as_str())));
                    match file_name {
                        Some(name) => {
                            file.with_header("Content-Disposition", format_args!("attachment; filename=\"{name}\"")).write_to(connection, response_writer).await
                        }
                        None => file.write_to(connection, response_writer).await,
                    }
                }
            },
            Err(channel_error) => {
                (StatusCode::SERVICE_UNAVAILABLE, format_args!("{channel_error}\r\n"))
                    .write_to(connection, response_writer)
                    .await
            }
        }
    }

    //endregion

    /// Answers with only a status and a short message
    async fn write_status<R: Read, W: ResponseWriter<Error = R::Error>>(
        request: Request<'_, R>,
        response_writer: W,
        status_code: StatusCode,
        message: &'static str,
    ) -> Result<ResponseSent, W::Error> {
        (status_code, format_args!("{message}\r\n"))
            .write_to(request.body_connection.finalize().await?, response_writer)
            .await
    }
}
