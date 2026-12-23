//! Systems (largely) common to both STD and Embassy

use feagi_basis::feagi_message::request::feagi_request_message_grouping::FeagiRequestCategoryGroup;
use feagi_basis::parallelism::feagi_channel::request_response_channel::FeagiRequestResponseChannelBackend;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiLegacyReply, FeagiLegacyRequest};
use routing::{FeagiRestGroupRouter, RestCategoryRoutes};
use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiRequestMessageDescriptor;
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiRequestCategory;
use feagi_basis::feagi_message::request::feagi_request_message_grouping::{NMDes, NNull};
use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;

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

/// 400 and the error as it is. The default of the REST server
pub struct AsMessages;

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
pub(crate) fn build_router_with_routes<Refusals, Routes: RestCategoryRoutes<Refusals>>(
    routes: Routes,
    max_body_len: Option<usize>,
    legacy_replies: &'static [&'static [FeagiLegacyReply]],
    legacy_requests: &'static [&'static [FeagiLegacyRequest]],
    #[cfg(feature = "open_api_endpoint")] open_api_json: Option<&'static str>,
) -> picoserve::Router<impl picoserve::routing::PathRouter> {
    let router = picoserve::Router::from_service(FeagiRestGroupRouter::<Routes, Refusals>::new(routes, max_body_len, legacy_replies, legacy_requests));

    // OpenAPI / Swagger
    #[cfg(feature = "open_api_endpoint")]
    let router = {
        use super::open_api_builder::OPEN_API_JSON_PATH;
        use picoserve::routing::get_service;

        let router = router.route(OPEN_API_JSON_PATH, get_service(OpenApiDocumentService { open_api_json }));

        // Serves the Swagger UI page and the CSS and JS files it loads beside that page.
        #[cfg(feature = "swagger_web_ui")]
        let router = {
            use picoserve::response::{File, StatusCode};
            use picoserve::routing::get;

            pub const HTML: &str = include_str!("../../../../resources_swagger/feagi-server.html");
            pub const CSS: &[u8] = include_bytes!("../../../../resources_swagger/swagger-ui.css");
            pub const JS: &[u8] = include_bytes!("../../../../resources_swagger/swagger-ui-bundle.js");

            // TODO CDN link on our cloud for deployments where we cannot fit the above data in the library

            const SWAGGER_FOLDER_PATH: &str = "/swagger-ui/";
            const SWAGGER_HTML_PATH: &str = "/swagger-ui/feagi-server.html";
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

/// Answers with the OpenAPI document it holds, or 404 if it holds none
#[cfg(feature = "open_api_endpoint")]
struct OpenApiDocumentService {
    open_api_json: Option<&'static str>,
}

#[cfg(feature = "open_api_endpoint")]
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
/// methods may share a path. Read messages take their payload from the URL query, all others
/// from a json body, or from both. Responses are json: the response payload on success, or the message's error, written as
/// the server's `Refusals` says
pub mod routing {
    use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
    use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiRequestCategory, FeagiRequestPayloadDecoder};
    use feagi_basis::feagi_message::request::feagi_request_message_grouping::{FeagiConfiguredCategoryRequester, NCat, NNull};
    use feagi_basis::parallelism::feagi_channel::request_response_channel::FeagiRequestResponseChannelBackend;
    use picoserve::io::Read;
    use picoserve::request::{Path, Request};
    use picoserve::url_encoded::UrlEncodedString;
    use picoserve::response::{IntoResponse, Json, ResponseWriter, StatusCode};
    use picoserve::routing::PathRouterService;
    use picoserve::ResponseSent;
    use super::{AsMessages, MessageRefusals, Refusal};
    use core::marker::PhantomData;
    #[cfg(feature = "alloc")]
    use super::super::legacy_replies::{body_of, old_payload, shape_of, shaped_body};
    use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiLegacyBody, FeagiLegacyReply, FeagiLegacyReplyShape, FeagiLegacyRequest};

    /// Most segments a request path may have. Longer paths are answered with 404
    pub const MAX_PATH_SEGMENTS: usize = 16;
    /// Longest a decoded path segment may be. Paths with longer segments are answered with 404
    pub const MAX_PATH_SEGMENT_LEN: usize = 128;
    /// Space for unescaping strings while parsing a json body without an allocator
    #[cfg(not(feature = "alloc"))]
    const JSON_UNESCAPE_BUFFER_LEN: usize = 256;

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

    /// The `PathRouterService` serving every message of every category of a group
    pub struct FeagiRestGroupRouter<Routes, Refusals = AsMessages> {
        refusals: PhantomData<fn() -> Refusals>,
        routes: Routes,
        max_body_len: Option<usize>,
        legacy_replies: &'static [&'static [FeagiLegacyReply]],
        legacy_requests: &'static [&'static [FeagiLegacyRequest]],
    }

    impl<Refusals, Routes: RestCategoryRoutes<Refusals>> FeagiRestGroupRouter<Routes, Refusals> {
        /// `max_body_len` is the longest body that is taken, in bytes. With none, a body has to fit the
        /// request buffer, as it always has to without an allocator
        pub fn new(routes: Routes, max_body_len: Option<usize>, legacy_replies: &'static [&'static [FeagiLegacyReply]], legacy_requests: &'static [&'static [FeagiLegacyRequest]]) -> Self {
            FeagiRestGroupRouter { refusals: PhantomData, routes, max_body_len, legacy_replies, legacy_requests }
        }
    }

    impl<State, Refusals, Routes: RestCategoryRoutes<Refusals>> PathRouterService<State> for FeagiRestGroupRouter<Routes, Refusals> {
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
            #[cfg(feature = "alloc")]
            let legacy = LegacyCall {
                reply: shape_of(self.legacy_replies, method, &segments),
                body: body_of(self.legacy_requests, method, &segments),
            };
            // Without an allocator every call is read and written as its message says
            #[cfg(not(feature = "alloc"))]
            let legacy = LegacyCall { reply: FeagiLegacyReplyShape::AsIs, body: None };
            match self.routes.try_handle(&segments, method, self.max_body_len, legacy, request, response_writer).await {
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
    pub trait RestCategoryRoutes<Refusals = AsMessages> {
        /// Handles the request with the message of `method` at `segments`, if there is one. Each
        /// category finds its message with its generated path matcher, and only the category
        /// that matches awaits anything, so futures nest once per category rather than once per
        /// message
        async fn try_handle<'r, R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            segments: &[&str],
            method: Option<FeagiMessageEnum>,
            max_body_len: Option<usize>,
            legacy: LegacyCall,
            request: Request<'r, R>,
            response_writer: W,
        ) -> RouteOutcome<'r, R, W>;

        /// Whether any message, of any method, is at `segments`
        fn any_path_matches(&self, segments: &[&str]) -> bool;
    }

    impl<Refusals> RestCategoryRoutes<Refusals> for NNull {
        async fn try_handle<'r, R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            _segments: &[&str],
            _method: Option<FeagiMessageEnum>,
            _max_body_len: Option<usize>,
            _legacy: LegacyCall,
            request: Request<'r, R>,
            response_writer: W,
        ) -> RouteOutcome<'r, R, W> {
            RouteOutcome::NotHandled { request, response_writer }
        }

        fn any_path_matches(&self, _segments: &[&str]) -> bool {
            false
        }
    }

    impl<Category, Channels, Tail, Refusals> RestCategoryRoutes<Refusals> for NCat<FeagiConfiguredCategoryRequester<Category, Channels>, Tail>
    where
        Category: FeagiRequestCategory,
        Channels: FeagiRequestResponseChannelBackend,
        FeagiCategoryRequester<Category, Channels>: Clone,
        Category::NestedMessageDescriptors: MessageRefusals<Category, Refusals>,
        Tail: RestCategoryRoutes<Refusals>,
    {
        async fn try_handle<'r, R: Read, W: ResponseWriter<Error = R::Error>>(
            &self,
            segments: &[&str],
            method: Option<FeagiMessageEnum>,
            max_body_len: Option<usize>,
            legacy: LegacyCall,
            request: Request<'r, R>,
            response_writer: W,
        ) -> RouteOutcome<'r, R, W> {
            let path_match = method.and_then(|method| Category::match_message_path(self.head.configurables, method, segments));
            match (path_match, method) {
                (Some(path_match), Some(method)) => {
                    RouteOutcome::Handled(respond_to_message::<Category, Channels, Refusals, R, W>(&self.head.requester, path_match, method, max_body_len, legacy, request, response_writer).await)
                }
                // Categories may share a base path, so the rest are still tried
                _ => self.tail.try_handle(segments, method, max_body_len, legacy, request, response_writer).await,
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
    async fn respond_to_message<Category, Channels, Refusals, R, W>(
        requester: &FeagiCategoryRequester<Category, Channels>,
        path_match: Category::PathMatch,
        method: FeagiMessageEnum,
        max_body_len: Option<usize>,
        legacy: LegacyCall,
        mut request: Request<'_, R>,
        response_writer: W,
    ) -> Result<ResponseSent, W::Error>
    where
        Category: FeagiRequestCategory,
        Channels: FeagiRequestResponseChannelBackend,
        FeagiCategoryRequester<Category, Channels>: Clone,
        Category::NestedMessageDescriptors: MessageRefusals<Category, Refusals>,
        R: Read,
        W: ResponseWriter<Error = R::Error>,
    {
        // Refused before anything is read. Without an allocator the buffer is the limit, so this is not used
        #[cfg(feature = "alloc")]
        if max_body_len.is_some_and(|most| request.body_connection.content_length() > most) {
            return write_status(request, response_writer, StatusCode::PAYLOAD_TOO_LARGE, "Payload Too Large").await;
        }
        #[cfg(not(feature = "alloc"))]
        let _ = max_body_len;
        // A body too long for the request buffer is read into this
        #[cfg(feature = "alloc")]
        let mut long_body = alloc::vec::Vec::new();

        // Read messages take their payload from the URL query, and so do Delete messages that sent no
        // body (the old interface's DELETE calls name their fields in the query). All others take a json body,
        // and with it what the query has: the old interface's modulator calls name the modulator there
        let category_request = if method == FeagiMessageEnum::Read
            || (method == FeagiMessageEnum::Delete && request.body_connection.content_length() == 0)
        {
            Category::decode_request(path_match, RestPayload::Query(request.parts.query().unwrap_or_default()))
        } else if request.body_connection.content_length() == 0 {
            Category::decode_request(path_match, RestPayload::Empty)
        } else {
            let body = request.body_connection.body();
            #[cfg(feature = "alloc")]
            let read = if max_body_len.is_some() && !body.entire_body_fits_into_buffer() {
                long_body.resize(body.content_length(), 0);
                body.reader().read_exact(&mut long_body).await.ok().map(|()| long_body.as_slice())
            } else {
                body.read_all().await.ok().map(|body| &*body)
            };
            #[cfg(not(feature = "alloc"))]
            let read = body.read_all().await.ok().map(|body| &*body);
            read.and_then(|body| {
                let query = request.parts.query().unwrap_or_default();
                Category::decode_request(path_match, RestPayload::Json { body, query, old_form: legacy.body })
            })
        };
        let Some(category_request) = category_request else {
            return write_status(request, response_writer, StatusCode::BAD_REQUEST, "Request payload could not be parsed").await;
        };

        // A clone has its own reply channel, so concurrent requests to the same category do not
        // share one
        let response = requester.clone().make_request(category_request).await;

        let connection = request.body_connection.finalize().await?;
        match response {
            Ok(response) if Category::response_is_error(&response) => {
                match <Category::NestedMessageDescriptors as MessageRefusals<Category, Refusals>>::refusal(response) {
                    (Refusal::AsMessage { status }, response) => {
                        Json(response)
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
            Ok(response) => write_reply(legacy.reply, response, connection, response_writer).await,
            Err(channel_error) => {
                (StatusCode::SERVICE_UNAVAILABLE, format_args!("{channel_error}\r\n"))
                    .write_to(connection, response_writer)
                    .await
            }
        }
    }

    /// Writes a successful reply, in the shape the old interface gave this call
    async fn write_reply<Reply: serde::Serialize, R: Read, W: ResponseWriter<Error = R::Error>>(
        shape: FeagiLegacyReplyShape,
        response: Reply,
        connection: picoserve::response::Connection<'_, R>,
        response_writer: W,
    ) -> Result<ResponseSent, W::Error> {
        #[cfg(feature = "alloc")]
        if shape != FeagiLegacyReplyShape::AsIs {
            if let Some(body) = shaped_body(shape, &response) {
                return picoserve::response::Response::ok(body.as_str()).with_content_type("application/json").write_to(connection, response_writer).await;
            }
        }
        #[cfg(not(feature = "alloc"))]
        let _ = shape;
        Json(response).write_to(connection, response_writer).await
    }

    /// How the old interface read and wrote a call, where it differs from the message
    #[derive(Clone, Copy)]
    pub struct LegacyCall {
        reply: FeagiLegacyReplyShape,
        body: Option<FeagiLegacyBody>,
    }

    /// Where a REST request's payload comes from
    enum RestPayload<'a> {
        /// The URL query, for Read messages and body-less Delete messages
        Query(UrlEncodedString<'a>),
        /// A json body. A URL query adds to its fields
        Json { body: &'a [u8], query: UrlEncodedString<'a>, old_form: Option<FeagiLegacyBody> },
        /// No body was sent
        Empty,
    }

    impl FeagiRequestPayloadDecoder for RestPayload<'_> {
        fn decode_payload<Payload: serde::de::DeserializeOwned>(self) -> Option<Payload> {
            match self {
                RestPayload::Query(query) => picoserve::url_encoded::deserialize_form(query).ok().or_else(deserialize_nothing),
                // A call without a payload takes any body, as the old interface never looked at it
                #[cfg(feature = "alloc")]
                RestPayload::Json { body, query, old_form } => deserialize_nothing().or_else(|| match old_form.and_then(|form| old_payload(form, body)) {
                    Some(payload) => Some(payload),
                    None if query.is_empty() => serde_json::from_slice(body).ok(),
                    None => super::body_and_query::decode(body, query),
                }),
                // Can't parse flattened payloads, or any other whose fields aren't known ahead
                #[cfg(not(feature = "alloc"))]
                RestPayload::Json { body, .. } => deserialize_nothing().or_else(|| serde_json_core::from_slice_escaped(body, &mut [0; JSON_UNESCAPE_BUFFER_LEN]).ok().map(|(payload, _)| payload)),
                RestPayload::Empty => deserialize_nothing(),
            }
        }
    }

    /// The payload of a request that sent none. Only succeeds for `()`
    fn deserialize_nothing<Payload: serde::de::DeserializeOwned>() -> Option<Payload> {
        Payload::deserialize(serde::de::value::UnitDeserializer::<serde::de::value::Error>::new()).ok()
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

/// Reads a payload of which some fields are in the json body, and others in the URL query
#[cfg(feature = "alloc")]
mod body_and_query {
    use alloc::string::String;
    use core::fmt;
    use picoserve::url_encoded::UrlEncodedString;
    use core::marker::PhantomData;
    use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, Error, MapAccess, Visitor};

    /// None if either can't be read, the payload lacks a field, or both have the same one
    pub(super) fn decode<Payload: DeserializeOwned>(body: &[u8], query: UrlEncodedString<'_>) -> Option<Payload> {
        let mut body = serde_json::Deserializer::from_slice(body);
        let payload = Payload::deserialize(BodyAndQuery { body: &mut body, query: query.0 }).ok()?;
        body.end().ok()?;
        Some(payload)
    }

    struct BodyAndQuery<'q, Body> {
        body: Body,
        query: &'q str,
    }

    impl<'de, Body: Deserializer<'de>> Deserializer<'de> for BodyAndQuery<'_, Body> {
        type Error = Body::Error;

        fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
            let query = self.query;
            self.body.deserialize_map(QueryFirst { visitor, query })
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct newtype_struct seq
            tuple tuple_struct map struct enum identifier ignored_any
        }
    }

    /// Shows a visitor the fields of the query, then those of the body
    struct QueryFirst<'q, V> {
        visitor: V,
        query: &'q str,
    }

    impl<'de, V: Visitor<'de>> Visitor<'de> for QueryFirst<'_, V> {
        type Value = V::Value;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.visitor.expecting(formatter)
        }

        fn visit_map<Fields: MapAccess<'de>>(self, body: Fields) -> Result<Self::Value, Fields::Error> {
            self.visitor.visit_map(QueryThenBody {
                query: self.query.split('&').filter(|field| !field.is_empty()),
                value: None,
                body,
            })
        }
    }

    struct QueryThenBody<Query, Fields> {
        query: Query,
        /// Of the field of the query whose name was read last
        value: Option<String>,
        body: Fields,
    }

    impl<'de, 'q, Query: Iterator<Item = &'q str>, Fields: MapAccess<'de>> MapAccess<'de> for QueryThenBody<Query, Fields> {
        type Error = Fields::Error;

        fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error> {
            let Some(field) = self.query.next() else {
                return self.body.next_key_seed(seed);
            };
            let (name, value) = field.split_once('=').unwrap_or((field, ""));
            self.value = Some(decoded(value)?);
            seed.deserialize(QueryText::new(decoded(name)?)).map(Some)
        }

        fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Self::Error> {
            match self.value.take() {
                Some(value) => seed.deserialize(QueryText::new(value)),
                None => self.body.next_value_seed(seed),
            }
        }
    }

    /// A name or a value of the query. A field that is a number, or true or false, is read as one. If a payload is flattened the kind of its
    /// fields isn't known, so there they are all texts
    struct QueryText<E> {
        text: String,
        error: PhantomData<E>,
    }

    impl<E> QueryText<E> {
        fn new(text: String) -> Self {
            Self { text, error: PhantomData }
        }
    }

    /// Reads the text as what the field is
    macro_rules! parse_text {
        ($($deserialize:ident $visit:ident)*) => {
            $(fn $deserialize<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, E> {
                visitor.$visit(self.text.parse().map_err(E::custom)?)
            })*
        };
    }

    impl<'de, E: Error> Deserializer<'de> for QueryText<E> {
        type Error = E;

        fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, E> {
            visitor.visit_string(self.text)
        }

        fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, E> {
            visitor.visit_some(self)
        }

        fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, E> {
            visitor.visit_newtype_struct(self)
        }

        fn deserialize_enum<V: Visitor<'de>>(self, _name: &'static str, _variants: &'static [&'static str], visitor: V) -> Result<V::Value, E> {
            visitor.visit_enum(serde::de::value::StringDeserializer::new(self.text))
        }

        parse_text! {
            deserialize_bool visit_bool
            deserialize_i8 visit_i8 deserialize_i16 visit_i16 deserialize_i32 visit_i32 deserialize_i64 visit_i64
            deserialize_u8 visit_u8 deserialize_u16 visit_u16 deserialize_u32 visit_u32 deserialize_u64 visit_u64
            deserialize_f32 visit_f32 deserialize_f64 visit_f64
        }

        serde::forward_to_deserialize_any! {
            i128 u128 char str string bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
        }
    }

    fn decoded<E: Error>(text: &str) -> Result<String, E> {
        let characters = UrlEncodedString(text).chars();
        characters.map(|character| character.map(|character| character.into_char()).map_err(E::custom)).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[derive(serde::Deserialize, Debug, PartialEq)]
        #[serde(deny_unknown_fields)]
        struct Place {
            region: String,
            x: i32,
            share: Option<f32>,
            is_new: Option<bool>,
            mode: Option<Mode>,
        }

        #[derive(serde::Deserialize, Debug, PartialEq)]
        #[serde(rename_all = "snake_case")]
        enum Mode {
            RewireAll,
        }

        #[test]
        fn a_field_is_read_the_same_from_either_place() {
            let read = |query, body: &str| decode::<Place>(body.as_bytes(), UrlEncodedString(query));
            let expected = Place {
                region: "a b".into(),
                x: -5,
                share: Some(0.5),
                is_new: Some(true),
                mode: Some(Mode::RewireAll),
            };
            let all_in_query = "region=a%20b&x=-5&share=0.5&is_new=true&mode=rewire_all";
            assert_eq!(read(all_in_query, "{}").as_ref(), Some(&expected));
            let rest = r#"{"x": -5, "share": 0.5, "is_new": true, "mode": "rewire_all"}"#;
            assert_eq!(read("region=a+b", rest).as_ref(), Some(&expected));
            // Not of the kind of the field, not a field, twice, left out, and a body that isn't an object or goes on
            for (query, body) in [
                ("x=five", r#"{"region": "a"}"#),
                ("x=1.5", r#"{"region": "a"}"#),
                ("x=1&is_new=1", r#"{"region": "a"}"#),
                ("x=1&y=2", r#"{"region": "a"}"#),
                ("x=1", r#"{"region": "a", "x": 1}"#),
                ("x=1&x=1", r#"{"region": "a"}"#),
                ("x=1", "{}"),
                ("x=1", "[]"),
                ("x=1", r#"{"region": "a"} {}"#),
            ] {
                assert_eq!(read(query, body), None, "{query} {body}");
            }
        }
    }
}
