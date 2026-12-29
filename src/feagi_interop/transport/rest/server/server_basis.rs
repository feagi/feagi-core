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
    use core::future::{poll_fn, Future};
    use core::marker::PhantomData;
    use core::pin::{pin, Pin};
    use core::task::{Context, Poll};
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

    fn is_time_out(error: &impl picoserve::io::Error) -> bool {
        matches!(error.kind(), picoserve::io::ErrorKind::TimedOut)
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
            // Made anew for each use: a chain kept in a local would be part of this future and grow it with each category
            let answers = || self.routes.answers::<R, W>(&self.forms, &self.refusals, self.max_body_len, &self.slow_requests);
            // The future of the category that takes the request is made here, and stays here
            let mut answering = pin!(answers().nothing());
            let mut call = Some((request, response_writer));
            answers().start(&segments, method, &mut call, answering.as_mut());
            let poll = poll_of(answers());
            match call {
                // Only on a miss: was it the method, or the path
                Some((request, response_writer)) if self.routes.any_path_matches(&segments) => {
                    write_status(request, response_writer, StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed").await
                }
                Some((request, response_writer)) => write_status(request, response_writer, StatusCode::NOT_FOUND, "Not Found").await,
                // A category took the request, so its future is in place
                None => poll_fn(|cx| poll(answering.as_mut(), cx)).await,
            }
        }
    }

    //endregion

    //region Category

    /// Finds the category a request is for. Implemented for the `NCat` chain of a group's
    /// `FeagiConfiguredCategoryRequester`s
    pub trait RestCategoryRoutes<Forms = AsMessages, Refusals = NothingRefused> {
        /// What answers a request with these categories
        fn answers<'a, 'r, R, W>(
            &'a self,
            forms: &'a Forms,
            refusals: &'a Refusals,
            max_body_len: Option<usize>,
            slow_requests: &'a Cell<usize>,
        ) -> impl CategoryAnswers<(Request<'r, R>, W), Output = Result<ResponseSent, W::Error>>
        where
            R: Read + 'r,
            W: ResponseWriter<Error = R::Error>;

        /// Whether any message, of any method, is at `segments`
        fn any_path_matches(&self, segments: &[&str]) -> bool;
    }

    /// Holds the future that answers a request, as deep in the chain as its category. As large as the largest of them
    enum Answering<Head, Tail> {
        Nothing,
        Head(Head),
        Tail(Tail),
    }

    /// The categories of a chain, ready to take one request. The walk to its category is a plain call, so the
    /// futures of the categories don't hold each other
    pub trait CategoryAnswers<Call> {
        type Output;
        /// The `Answering` of this chain
        type Answering;

        fn nothing(&self) -> Self::Answering;

        /// Takes `call` if a category has a message of `method` at `segments`, and makes its future in `place`
        fn start(&self, segments: &[&str], method: Option<FeagiMessageEnum>, call: &mut Option<Call>, place: Pin<&mut Self::Answering>);

        /// Only for a `place` in which `start` has made a future
        fn poll(place: Pin<&mut Self::Answering>, cx: &mut Context<'_>) -> Poll<Self::Output>;
    }

    /// `CategoryAnswers::poll` as a function
    type PollAnswer<Answering, Output> = fn(Pin<&mut Answering>, &mut Context<'_>) -> Poll<Output>;

    /// The `poll` of a chain whose type has no name. Takes the chain, which is not needed after `start`
    fn poll_of<Call, Answers: CategoryAnswers<Call>>(_answers: Answers) -> PollAnswer<Answers::Answering, Answers::Output> {
        Answers::poll
    }

    /// The end of a chain, which takes no request
    struct NoCategory<Output>(PhantomData<Output>);

    impl<Call, Output> CategoryAnswers<Call> for NoCategory<Output> {
        type Output = Output;
        type Answering = ();

        fn nothing(&self) {}

        fn start(&self, _segments: &[&str], _method: Option<FeagiMessageEnum>, _call: &mut Option<Call>, _place: Pin<&mut ()>) {}

        fn poll(_place: Pin<&mut ()>, _cx: &mut Context<'_>) -> Poll<Output> {
            nothing_started()
        }
    }

    /// The router only polls once a category took the request, which made its future in the same step
    fn nothing_started<Output>() -> Output {
        unreachable!("polled with no request started")
    }

    /// One category of a chain. `make` makes the future answering one of its messages
    struct OneCategory<Category: FeagiRequestCategory, Make, Tail> {
        configurables: &'static Category::Configurables,
        make: Make,
        tail: Tail,
    }

    impl<Call, Category, Make, Answer, Tail> CategoryAnswers<Call> for OneCategory<Category, Make, Tail>
    where
        Category: FeagiRequestCategory,
        Make: Fn(Category::PathMatch, FeagiMessageEnum, Call) -> Answer,
        Answer: Future,
        Tail: CategoryAnswers<Call, Output = Answer::Output>,
    {
        type Output = Answer::Output;
        type Answering = Answering<Answer, Tail::Answering>;

        fn nothing(&self) -> Self::Answering {
            Answering::Nothing
        }

        fn start(&self, segments: &[&str], method: Option<FeagiMessageEnum>, call: &mut Option<Call>, mut place: Pin<&mut Self::Answering>) {
            let path_match = method.and_then(|method| Category::match_message_path(self.configurables, method, segments));
            match (path_match, method) {
                (Some(path_match), Some(method)) => place_head(place, call, |call| (self.make)(path_match, method, call)),
                // Categories may share a base path, so the rest are still tried
                _ => {
                    place_tail(place.as_mut(), || self.tail.nothing());
                    if let Answering::Tail(tail) = project(place) {
                        self.tail.start(segments, method, call, tail);
                    }
                }
            }
        }

        fn poll(place: Pin<&mut Self::Answering>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            match project(place) {
                Answering::Head(answer) => answer.poll(cx),
                Answering::Tail(tail) => Tail::poll(tail, cx),
                Answering::Nothing => nothing_started(),
            }
        }
    }

    // Both `place_` helpers stay out of line: a value as large as a future would otherwise be part of every
    // frame of the walk, and the stack need would rise with the square of the number of categories

    /// Takes `call` and makes its future in `place`
    #[inline(never)]
    fn place_head<Call, Head, Tail>(mut place: Pin<&mut Answering<Head, Tail>>, call: &mut Option<Call>, make: impl FnOnce(Call) -> Head) {
        if let Some(call) = call.take() {
            place.set(Answering::Head(make(call)));
        }
    }

    #[inline(never)]
    fn place_tail<Head, Tail>(mut place: Pin<&mut Answering<Head, Tail>>, nothing: impl FnOnce() -> Tail) {
        place.set(Answering::Tail(nothing()));
    }

    /// The pinned content of a pinned `Answering`
    fn project<Head, Tail>(place: Pin<&mut Answering<Head, Tail>>) -> Answering<Pin<&mut Head>, Pin<&mut Tail>> {
        // SAFETY: what a pinned `Answering` holds is pinned with it. It is never moved out, only dropped where
        // it is by `Pin::set`, and `Answering` has no `Drop` or `Unpin` implementation of its own
        unsafe {
            match place.get_unchecked_mut() {
                Answering::Nothing => Answering::Nothing,
                Answering::Head(head) => Answering::Head(Pin::new_unchecked(head)),
                Answering::Tail(tail) => Answering::Tail(Pin::new_unchecked(tail)),
            }
        }
    }

    impl<Forms, Refusals> RestCategoryRoutes<Forms, Refusals> for NNull {
        fn answers<'a, 'r, R, W>(
            &'a self,
            _forms: &'a Forms,
            _refusals: &'a Refusals,
            _max_body_len: Option<usize>,
            _slow_requests: &'a Cell<usize>,
        ) -> impl CategoryAnswers<(Request<'r, R>, W), Output = Result<ResponseSent, W::Error>>
        where
            R: Read + 'r,
            W: ResponseWriter<Error = R::Error>,
        {
            NoCategory(PhantomData)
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
        fn answers<'a, 'r, R, W>(
            &'a self,
            forms: &'a Forms,
            refusals: &'a Refusals,
            max_body_len: Option<usize>,
            slow_requests: &'a Cell<usize>,
        ) -> impl CategoryAnswers<(Request<'r, R>, W), Output = Result<ResponseSent, W::Error>>
        where
            R: Read + 'r,
            W: ResponseWriter<Error = R::Error>,
        {
            OneCategory::<Category, _, _> {
                configurables: self.head.configurables,
                make: move |path_match, method, (request, response_writer): (Request<'r, R>, W)| {
                    respond_to_message(forms, &self.head.requester, path_match, method, refusals, max_body_len, slow_requests, request, response_writer)
                },
                tail: self.tail.answers::<R, W>(forms, refusals, max_body_len, slow_requests),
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
        // The body didn't come in time, so nothing is asked of anyone
        let mut timed_out = false;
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
            let timed_out_reading = |error: picoserve::request::ReadAllBodyError| {
                matches!(error, picoserve::request::ReadAllBodyError::IO(picoserve::io::ErrorKind::TimedOut))
            };
            #[cfg(feature = "alloc")]
            let body = if max_body_len.is_some() && !body.entire_body_fits_into_buffer() {
                long_body.resize(body.content_length(), 0);
                let read = body.reader().read_exact(&mut long_body).await;
                timed_out = matches!(&read, Err(picoserve::io::ReadExactError::Other(error)) if is_time_out(error));
                read.ok().map(|()| long_body.as_slice())
            } else {
                body.read_all().await.map_err(|error| timed_out = timed_out_reading(error)).ok().map(|body| &*body)
            };
            #[cfg(not(feature = "alloc"))]
            let body = body.read_all().await.map_err(|error| timed_out = timed_out_reading(error)).ok().map(|body| &*body);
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
            None if timed_out => {
                let message = "The data didn't arrive in time, so nothing was changed. Check your connection, then try again";
                return write_status(request, response_writer, StatusCode::REQUEST_TIMEOUT, message).await;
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

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::routing::{FeagiRestGroupRouter, RestCategoryRoutes};
    use super::{NothingRefused, ReadError, Refusal, RestForm, RestReply, SentRequest, WriteRefusal, HTTP_BUFFER_LEN};
    use core::cell::Cell;
    use core::convert::Infallible;
    use crate::basis::feagi_basis_proc_common::define_request_message_category;
    use crate::basis::feagi_message::feagi_message_description::FeagiFieldKind;
    use crate::basis::feagi_message::feagi_message_path::parameters::FeagiMessagePathParameterElement;
    use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
    use crate::basis::feagi_message::request::feagi_request_message_grouping::{FeagiConfiguredCategoryRequester, NCat, NNull};
    use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
    use crate::basis::parallelism::block_on_thread;
    use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    thread_local! {
        /// Where the stack was in the path matcher of the last category, and where its call was read
        static WALK: Cell<usize> = const { Cell::new(0) };
        static READ: Cell<usize> = const { Cell::new(0) };
    }

    #[inline(never)]
    fn stack_address() -> usize {
        let here = 0u8;
        core::hint::black_box(&here) as *const u8 as usize
    }

    /// A path parameter. Parsing it is the only step of the walk a test can see from inside
    #[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    pub struct Spot;

    impl core::str::FromStr for Spot {
        type Err = Infallible;
        fn from_str(_: &str) -> Result<Self, Infallible> {
            WALK.set(stack_address());
            Ok(Spot)
        }
    }

    impl FeagiMessagePathParameterElement for Spot {
        const KIND: FeagiFieldKind = FeagiFieldKind::Object;
        fn write_path_segment<W: core::fmt::Write>(&self, out: &mut W) -> core::fmt::Result {
            out.write_str("spot")
        }
    }

    define_request_message_category! {
        category_name: "Probe",
        base_path: "probes",
        category_description: "The category that is asked",
        read: {
            "Spot": {
                path: "spots/:spot<Spot>",
                description: "Read a spot",
            },
        },
    }

    define_request_message_category! {
        category_name: "Other",
        base_path: "others",
        category_description: "A category that is walked past",
        read: {
            "Nothing": {
                path: "nothing",
                description: "Not asked",
            },
        },
    }

    /// Answers where the call is read, so that no responder is needed
    struct Probe;

    impl RestForm<ProbeRequestCategory> for Probe {
        async fn read(&self, _call: ProbePathMatch, _sent: SentRequest<'_>) -> Result<ProbeRequests, ReadError<ProbeResponses>> {
            READ.set(stack_address());
            Err(ReadError::Answered(200, "\"read\""))
        }

        fn write(response: ProbeResponses) -> RestReply<ProbeResponses> {
            RestReply::AsMessage(response)
        }
    }

    impl RestForm<OtherRequestCategory> for Probe {
        async fn read(&self, _call: OtherPathMatch, _sent: SentRequest<'_>) -> Result<OtherRequests, ReadError<OtherResponses>> {
            Err(ReadError::Unreadable)
        }

        fn write(response: OtherResponses) -> RestReply<OtherResponses> {
            RestReply::AsMessage(response)
        }
    }

    impl<Error: FeagiMessageError> WriteRefusal<Error> for Probe {
        fn write(_error: &Error) -> Refusal {
            Refusal::AsMessage { status: 400 }
        }
    }

    /// A connection that sends one request and keeps the reply
    struct Wire<'w> {
        sent: &'w [u8],
        answered: &'w mut Vec<u8>,
    }

    impl<'w> picoserve::io::Socket<()> for Wire<'w> {
        type Error = Infallible;
        type ReadHalf<'a>
            = &'a [u8]
        where
            Self: 'a;
        type WriteHalf<'a>
            = Reply<'a>
        where
            Self: 'a;

        fn split(&mut self) -> (Self::ReadHalf<'_>, Self::WriteHalf<'_>) {
            (self.sent, Reply(self.answered))
        }

        async fn abort<T: picoserve::Timer<()>>(self, _: &picoserve::Timeouts, _: &T) -> Result<(), picoserve::Error<Infallible>> {
            Ok(())
        }

        async fn shutdown<T: picoserve::Timer<()>>(self, _: &picoserve::Timeouts, _: &T) -> Result<(), picoserve::Error<Infallible>> {
            Ok(())
        }
    }

    /// The sending side, as picoserve writes to a `Vec` only in its own tests
    struct Reply<'a>(&'a mut Vec<u8>);

    impl picoserve::io::ErrorType for Reply<'_> {
        type Error = Infallible;
    }

    impl picoserve::io::BaseWrite for Reply<'_> {
        async fn write(&mut self, bytes: &[u8]) -> Result<usize, Infallible> {
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        async fn flush(&mut self) -> Result<(), Infallible> {
            Ok(())
        }
    }

    impl picoserve::io::Write for Reply<'_> {
        async fn write_with<F: FnOnce(picoserve::mem::BorrowedCursor<'_>) -> R, R>(&mut self, f: F) -> Result<R, Infallible> {
            let mut buffer = [0u8; 1024];
            let mut buffer = picoserve::mem::BorrowedBuffer::new(&mut buffer);
            let output = f(buffer.unfilled());
            self.0.extend_from_slice(buffer.filled());
            Ok(output)
        }
    }

    #[derive(Clone)]
    struct NeverLate;

    impl picoserve::time::Timer<()> for NeverLate {
        async fn delay(&self, _: picoserve::time::Duration) {
            core::future::pending().await
        }
    }

    type Asked = NCat<FeagiConfiguredCategoryRequester<ProbeRequestCategory, Channels>, NNull>;
    type Past<Tail> = NCat<FeagiConfiguredCategoryRequester<OtherRequestCategory, Channels>, Tail>;
    type Past2<Tail> = Past<Past<Tail>>;
    type Past4<Tail> = Past2<Past2<Tail>>;
    type Past8<Tail> = Past4<Past4<Tail>>;

    fn asked() -> Asked {
        let requester = FeagiCategoryRequester::new(Channels::create_channels(1).0);
        NCat { head: FeagiConfiguredCategoryRequester { requester, configurables: &ProbeConfigurables {} }, tail: NNull }
    }

    fn past<Tail>(tail: Tail) -> Past<Tail> {
        let requester = FeagiCategoryRequester::new(Channels::create_channels(1).0);
        NCat { head: FeagiConfiguredCategoryRequester { requester, configurables: &OtherConfigurables {} }, tail }
    }

    fn past4<Tail>(tail: Tail) -> Past4<Tail> {
        past(past(past(past(tail))))
    }

    fn past8<Tail>(tail: Tail) -> Past8<Tail> {
        past(past(past(past(past(past(past(past(tail))))))))
    }

    /// Serves one request for the last category. Returns the size of the connection's future, which holds the router's
    #[inline(never)]
    fn serve_one<Routes: RestCategoryRoutes<Probe, NothingRefused>>(routes: Routes) -> usize {
        let router = picoserve::Router::from_service(FeagiRestGroupRouter::new(Probe, routes, NothingRefused, None));
        let config = picoserve::Config::new(picoserve::Timeouts::const_default());
        let mut buffer = [0u8; HTTP_BUFFER_LEN];
        let mut answered = Vec::new();
        let wire = Wire { sent: b"GET /probes/spots/1 HTTP/1.1\r\n\r\n", answered: &mut answered };
        let serving = picoserve::Server::custom(&router, NeverLate, &config, &mut buffer).serve(wire);
        let size = core::mem::size_of_val(&serving);
        assert!(block_on_thread(serving).is_ok());
        assert!(answered.starts_with(b"HTTP/1.1 200"));
        size
    }

    /// Depth of the stack in the walk and where the call is read, and the size of the future
    fn measure<Routes: RestCategoryRoutes<Probe, NothingRefused>>(routes: Routes) -> [usize; 3] {
        let top = stack_address();
        WALK.set(0);
        READ.set(0);
        let size = serve_one(routes);
        assert!(READ.get() != 0 && WALK.get() != 0, "nothing was measured");
        // Miri does not lay its stack out in one piece
        let depth = |address: usize| if cfg!(miri) { 0 } else { top - address };
        [depth(READ.get()), depth(WALK.get()), size]
    }

    #[test]
    fn stack_need_hardly_rises_with_the_number_of_categories() {
        // Larger than any thread of the server, so that a failure is an assertion and not an abort
        let measuring = std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
            let short = measure(past(past(asked())));
            let long = measure(past8(past8(past4(past(past(past(asked())))))));
            (short, long)
        });
        let (short, long) = measuring.unwrap().join().unwrap();
        println!("3 categories [read, walk, future] {short:?}, 24 categories {long:?}");
        for (place, (short, long)) in ["reading", "the walk", "the future"].iter().zip(short.into_iter().zip(long)) {
            assert!(long.saturating_sub(short) < 21 * 1024, "{place}: {short} to {long} bytes");
        }
    }
}
