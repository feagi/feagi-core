//! REST server routes on std

// TODO allow reconfiguring poll rate as a config var?

use crate::feagi_interop::transport::rest::server::error::FeagiRestServerError;
use crate::feagi_interop::transport::rest::server::server_basis::routing::RestCategoryRoutes;
use crate::feagi_interop::transport::rest::server::server_basis::{build_router_with_routes, serve_slot, AsMessages, GroupRestRoutes, RestServerWorkerBuilder, NothingRefused};
use crate::feagi_interop::transport::rest::server::web_page_access::{WebPageAccess, WebPageAccessLayer};
use core::cell::Cell;
use core::future::{poll_fn, Future};
use core::marker::PhantomData;
use core::pin::{pin, Pin};
use core::task::Poll;
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::basis::feagi_message::request::feagi_request_message_grouping::FeagiRequestCategoryGroup;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use crate::basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use crate::basis::{feagi_error, feagi_info};

//region Local Configs

/// One request per TCP connection. The read deadline covers a whole request, body included, so it is
/// long enough for a large upload over a slow network
static CONFIG: picoserve::Config = picoserve::Config::new(picoserve::Timeouts {
    read_request: picoserve::time::Duration::from_secs(30),
    ..picoserve::Timeouts::const_default()
})
.close_connection_after_response();

/// Requests queued for the server worker. Only `Stop` is ever sent so it doesn't need to be long here
const REQUEST_QUEUE_CAPACITY: usize = 1;

/// Connections served at the same time. Each takes one slot of the worker's future until it is
/// answered. A further one waits in the operating system's queue
pub const CONNECTION_SLOTS: usize = 4;

/// Default for `RestServerBuilderStd::accept_poll_interval`. Sets how often the server checks for
/// requests. Lowering this number decreases latency and potentially increases throughput but at the
/// cost of higher base CPU usage
const DEFAULT_ACCEPT_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_millis(10);

/// How long the server sleeps while a connection is open and none of them can go on. Sockets don't wake the
/// worker, so this bounds how late bytes of a client are seen. It is that of the genome manager's idle poll
const OPEN_CONNECTION_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_millis(1);

/// The target of the server's log lines
const LOG_COMPONENT: &str = "feagi::rest";

//endregion

//region Builder

/// Builds an HTTP server for the OpenAPI document and, when enabled, the Swagger UI, running on
/// its own std thread. Create it with `RestServerBuilder::new`
///
/// Serves an endpoint for every message of every category in `Group`. The group's requesters
/// and its categories' configurables are passed by value to `build_worker`, and are held by the
/// server for as long as it runs. `Forms` is how requests are read and replies are written
pub struct StdRestServerBuilder<Group, Forms = AsMessages, Refusals = NothingRefused> {
    /// The endpoint to bind to
    socket_address: core::net::SocketAddr,
    /// How long the server sleeps between checks while no connection is open. Bounds how late a
    /// new connection is accepted. Shorter intervals wake the thread more often while idle
    pub accept_poll_interval: core::time::Duration,
    /// Which web pages may use the server; others get 403 before anything is acted on. Requests without `Origin` are unaffected.
    /// Defaults to this computer only.
    pub web_page_access: WebPageAccess,
    /// The longest request body taken, in bytes. A longer one is answered with 413. With none, a
    /// body has to fit the request buffer (`HTTP_BUFFER_LEN`) beside the request line and headers
    pub max_body_len: Option<usize>,
    /// The OpenAPI document served at `OPEN_API_JSON_PATH`, built at compile time with
    /// `feagi_open_api_json!` for the same group. Without one, that path is answered with 404
    #[cfg(feature = "rest_open_api")]
    pub open_api_json: Option<&'static str>,
    forms: Forms,
    refusals: Refusals,
    _group: PhantomData<fn() -> Group>,
}

impl<Group> RestServerWorkerBuilder<FeagiRequestResponseChannelsAllocBackend> for StdRestServerBuilder<Group> {
    fn new(socket_address: core::net::SocketAddr) -> Self {
        StdRestServerBuilder {
            socket_address,
            accept_poll_interval: DEFAULT_ACCEPT_POLL_INTERVAL,
            web_page_access: WebPageAccess::default(),
            max_body_len: None,
            #[cfg(feature = "rest_open_api")]
            open_api_json: None,
            forms: AsMessages,
            refusals: NothingRefused,
            _group: PhantomData,
        }
    }
}

impl<Group, Refusals> StdRestServerBuilder<Group, AsMessages, Refusals> {
    /// Reads requests and writes replies as `forms` does, which keeps the server's other settings
    pub fn with_forms<Forms>(self, forms: Forms) -> StdRestServerBuilder<Group, Forms, Refusals> {
        StdRestServerBuilder {
            socket_address: self.socket_address,
            accept_poll_interval: self.accept_poll_interval,
            web_page_access: self.web_page_access,
            max_body_len: self.max_body_len,
            #[cfg(feature = "rest_open_api")]
            open_api_json: self.open_api_json,
            forms,
            refusals: self.refusals,
            _group: PhantomData,
        }
    }
}

impl<Group, Forms, Refusals> StdRestServerBuilder<Group, Forms, Refusals> {
    /// Refuses what `refusals` says, which keeps the server's other settings
    pub fn with_refusals<NewRefusals>(self, refusals: NewRefusals) -> StdRestServerBuilder<Group, Forms, NewRefusals> {
        StdRestServerBuilder {
            socket_address: self.socket_address,
            accept_poll_interval: self.accept_poll_interval,
            web_page_access: self.web_page_access,
            max_body_len: self.max_body_len,
            #[cfg(feature = "rest_open_api")]
            open_api_json: self.open_api_json,
            forms: self.forms,
            refusals,
            _group: PhantomData,
        }
    }
}

impl<Group, Forms: Send + 'static, Refusals: Send + 'static> FeagiWorkerBuilder<FeagiStdThreadSpawner>
    for StdRestServerBuilder<Group, Forms, Refusals>
where
    Group: FeagiRequestCategoryGroup<FeagiRequestResponseChannelsAllocBackend>,
    GroupRestRoutes<Group, FeagiRequestResponseChannelsAllocBackend>: RestCategoryRoutes<Forms, Refusals> + Send + 'static,
{
    type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;
    /// The group whose categories are served, and the configurables of those categories
    type BuildInputs = (Group, Group::Configurables);
    type BuildOutputs = ();
    type RequiredChannelPairs = ();
    type WorkerCommandHandler = RestServerCommandHandler;
    type WorkerStartError = FeagiRestServerError;

    /// Binds `socket_address` on the calling thread and makes it non-blocking, then starts the
    /// listener thread
    fn build_worker(
        self,
        spawner: &FeagiStdThreadSpawner,
        inputs: Self::BuildInputs,
    ) -> Result<(StdRestServerWorker, Self::BuildOutputs), WorkerStartError<Self::WorkerStartError>> {
        let listener = std::net::TcpListener::bind(self.socket_address).map_err(|source| {
            feagi_warn!(component::NETWORK, "Listening on {} failed: {}", self.socket_address, source);
            WorkerStartError::WorkerError(FeagiRestServerError::FailedToBindToSocket { address: self.socket_address, source })
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|_| WorkerStartError::WorkerError(FeagiRestServerError::FailedToConfigureSocket))?;
        let (group, configurables) = inputs;
        let routes = group.into_nested_categories(configurables);
        let (requester, requests) = FeagiRequestResponseChannelsAllocBackend::create_channels(REQUEST_QUEUE_CAPACITY);
        let accept_poll_interval = self.accept_poll_interval;
        let web_page_access = self.web_page_access;
        let max_body_len = self.max_body_len;
        let forms = self.forms;
        let refusals = self.refusals;
        #[cfg(feature = "rest_open_api")]
        let open_api_json = self.open_api_json;
        let handle = spawner.spawn_worker(move || {
            let router = build_router_with_routes(
                forms,
                routes,
                refusals,
                max_body_len,
                #[cfg(feature = "rest_open_api")]
                open_api_json,
            );

            // TODO delete me
            let router = route_brain_visualizer_startup(router);

            // Last, so it covers every route, including the ones added just above
            let router = router.layer(WebPageAccessLayer::new(web_page_access));

            run_rest_server(move || listener.accept(), requests, accept_poll_interval, router)
        })?;
        Ok((FeagiWorker::new(requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {}
}

//endregion

//region Worker
/// The Rest Server (STD) which allows accessing Requests of various categories via HTTP REST.
/// Optionally (configured by crate features) can init with an OpenAPI JSON endpoint and a
/// Swagger UI page for documentation, testing, and development
pub type StdRestServerWorker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;

/// Answers commands sent to the server worker. Only `Stop` is used, which needs no cleanup
pub struct RestServerCommandHandler;

impl FeagiWorkerCommandProcessor for RestServerCommandHandler {
    // No custom requests are defined
    type CustomRequest = ();
    type CustomResponse = ();

    async fn on_custom(&mut self, _request: ()) {}
}

/// Serves up to `CONNECTION_SLOTS` connections at once, all in this one future. Each slot accepts a connection
/// and serves it to its end. Sleeps when nothing could go on; a command or a reply of a category ends the sleep
/// early. Exits after acknowledging `Stop` or once the worker handle is dropped, closing the open connections
async fn run_rest_server<Router: picoserve::routing::PathRouter>(
    next_connection: impl Fn() -> NextConnection,
    requests: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    accept_poll_interval: core::time::Duration,
    router: picoserve::Router<Router>,
) {
    //let router = route_brain_visualizer_startup(router);
    let activity = Activity::default();
    let mut commands = pin!(FeagiWorkerCommandRouter::new(RestServerCommandHandler, requests).run_until_stopped());
    // Why slots, and not one connection after the other: a request waits for the reply of its worker, and a body
    // for the bytes of its client. One at a time, a slow or silent client holds up every other request, the
    // health check included, for up to the read deadline. The slots are futures that this one worker polls, so
    // it needs no thread and no lock of its own
    let slot = || serve_slot(&router, &CONFIG, StdThreadTimer, async || Some(accept(&next_connection, accept_poll_interval, &activity).await));
    let mut slots: [Pin<&mut _>; CONNECTION_SLOTS] = [pin!(slot()), pin!(slot()), pin!(slot()), pin!(slot())];

    poll_fn(|context| {
        activity.moved.set(false);
        if commands.as_mut().poll(context).is_ready() {
            return Poll::Ready(());
        }
        // A slot doesn't end: `accept` waits out every error
        if slots.iter_mut().any(|slot| slot.as_mut().poll(context).is_ready()) {
            return Poll::Ready(());
        }
        if !activity.moved.get() {
            std::thread::park_timeout(if activity.open.get() == 0 {
                accept_poll_interval
            } else {
                accept_poll_interval.min(OPEN_CONNECTION_POLL_INTERVAL)
            });
        }
        context.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

/// What the sockets of the slots tell the worker's loop
#[derive(Default)]
struct Activity {
    /// Some socket went on since the slots were last polled
    moved: Cell<bool>,
    /// Connections being served
    open: Cell<usize>,
    /// The last try to take a connection that ended was an error
    failing: Cell<bool>,
}

/// Does `operation` on a non-blocking socket, pending while it would block. Nothing wakes the task:
/// only for futures of `run_rest_server`, which polls again
async fn when_ready<T>(activity: &Activity, mut operation: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    poll_fn(|_| loop {
        match operation() {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Poll::Pending,
            result => {
                activity.moved.set(true);
                return Poll::Ready(result);
            }
        }
    })
    .await
}

/// What one try of the listener gives
type NextConnection = std::io::Result<(std::net::TcpStream, std::net::SocketAddr)>;

/// The next connection. After an error it waits a poll interval, without holding the other slots up, and tries again
async fn accept<'a>(next_connection: &impl Fn() -> NextConnection, retry_after: core::time::Duration, activity: &'a Activity) -> StdThreadSocket<'a> {
    loop {
        match when_ready(activity, next_connection).await {
            Ok((stream, _peer)) => {
                if activity.failing.replace(false) {
                    feagi_info!(LOG_COMPONENT, "The REST server takes connections again");
                }
                // Accepted streams don't inherit non-blocking mode on every platform. One that can't be set is dropped
                if stream.set_nonblocking(true).is_ok() {
                    activity.open.set(activity.open.get() + 1);
                    return StdThreadSocket { stream, activity };
                }
            }
            Err(error) => {
                if !activity.failing.replace(true) {
                    feagi_error!(LOG_COMPONENT, "The REST server can't take new connections and goes on trying: {}", error);
                }
                wait(retry_after).await;
            }
        }
    }
}

/// Pending at least once, also for no time, so that the worker's loop always gets to the commands
async fn wait(duration: core::time::Duration) {
    let start = std::time::Instant::now();
    let mut polled = false;
    poll_fn(|_| {
        if core::mem::replace(&mut polled, true) && start.elapsed() >= duration { Poll::Ready(()) } else { Poll::Pending }
    })
    .await
}
//endregion

//region patching TODO remove

const JSON_CONTENT_TYPE: &str = "application/json";

// const HEALTH_CHECK_JSON: &str = r#"{"genome_availability":true,"brain_readiness":true,"genome_validity":true,"genome_loading":false,"feagi_session":1,"genome_num":1,"burst_engine":true,"simulation_timestep":0.05,"influxdb_availability":false,"neuron_count_max":0,"synapse_count_max":0,"neuron_count":0,"synapse_count":0}"#;

// /// Brain Visualizer reads this body with `String.to_float()`, so the body is a JSON number.
// const SIMULATION_TIMESTEP_JSON: &str = "0.05";

// /// Brain Visualizer reads this body with `String.to_int()`, so the body is a JSON number.
// const VISUALIZATION_SKIP_RATE_JSON: &str = "1";

// /// Brain Visualizer reads this body with `String.to_int()`, so the body is a JSON number.
// const VISUALIZATION_SUPPRESSION_THRESHOLD_JSON: &str = "1";

// const CORTICAL_AREA_GEOMETRY_JSON: &str = "{}";

// const MORPHOLOGIES_JSON: &str = "{}";

// const CORTICAL_MAP_DETAILED_JSON: &str = "{}";

// /// One root region and no cortical areas. `parent_region_id` null marks the root.
// const REGIONS_MEMBERS_JSON: &str =
    // r#"{"root":{"title":"root","coordinate_2d":[0,0],"coordinate_3d":[0,0,0],"regions":[],"areas":[],"parent_region_id":null}}"#;

// const IPU_TYPES_JSON: &str = "{}";

// const OPU_TYPES_JSON: &str = "{}";

/// Genome load reads this as an array. An empty array means no classifiers.
const CLASSIFIERS_JSON: &str = "[]";

fn route_brain_visualizer_startup<R: picoserve::routing::PathRouter>(
    router: picoserve::Router<R>,
) -> picoserve::Router<impl picoserve::routing::PathRouter> {
    use picoserve::response::File;
    use picoserve::routing::get_service;

    fn json_file(body: &'static str) -> File {
        File::with_content_type(JSON_CONTENT_TYPE, body.as_bytes())
    }

    // Commented out routes are now answered by the system and genome manager responders
    router
        // .route("/v1/system/health_check", get_service(json_file(HEALTH_CHECK_JSON)))
        // .route("/v1/burst_engine/simulation_timestep", get_service(json_file(SIMULATION_TIMESTEP_JSON)))
        // .route(
            // "/v1/cortical_area/cortical_area/geometry",
            // get_service(json_file(CORTICAL_AREA_GEOMETRY_JSON)),
        // )
        // .route("/v1/morphology/morphologies", get_service(json_file(MORPHOLOGIES_JSON)))
        // .route(
            // "/v1/cortical_area/cortical_map_detailed",
            // get_service(json_file(CORTICAL_MAP_DETAILED_JSON)),
        // )
        // .route("/v1/region/regions_members", get_service(json_file(REGIONS_MEMBERS_JSON)))
        // .route("/v1/cortical_area/ipu/types", get_service(json_file(IPU_TYPES_JSON)))
        // .route("/v1/cortical_area/opu/types", get_service(json_file(OPU_TYPES_JSON)))
        // .route(
            // "/v1/system/cortical_area_visualization_skip_rate",
            // get_service(json_file(VISUALIZATION_SKIP_RATE_JSON)),
        // )
        // .route(
            // "/v1/system/cortical_area_visualization_suppression_threshold",
            // get_service(json_file(VISUALIZATION_SUPPRESSION_THRESHOLD_JSON)),
        // )
        .route("/v1/cortical_area/classifiers", get_service(json_file(CLASSIFIERS_JSON)))
}

//endregion

//region Internal Members

//region Picoserver Timer
/// Marker paired with [`StdThreadTimer`] and [`StdThreadSocket`].
struct StdThreadRuntime;

/// Ready once the duration has passed. Nothing wakes the task: only for futures of `run_rest_server`, which
/// polls again within its sleep
#[derive(Clone, Copy)]
struct StdThreadTimer;

impl picoserve::time::Timer<StdThreadRuntime> for StdThreadTimer {
    fn delay(&self, duration: picoserve::time::Duration) -> impl Future<Output = ()> {
        let end = std::time::Instant::now() + core::time::Duration::from_millis(duration.as_millis());
        poll_fn(move |_| if std::time::Instant::now() >= end { Poll::Ready(()) } else { Poll::Pending })
    }
}
//endregion

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
struct StdThreadIoError(std::io::Error);

impl picoserve::io::Error for StdThreadIoError {
    fn kind(&self) -> picoserve::io::ErrorKind {
        match self.0.kind() {
            std::io::ErrorKind::NotFound => picoserve::io::ErrorKind::NotFound,
            std::io::ErrorKind::PermissionDenied => picoserve::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::ConnectionRefused => picoserve::io::ErrorKind::ConnectionRefused,
            std::io::ErrorKind::ConnectionReset => picoserve::io::ErrorKind::ConnectionReset,
            std::io::ErrorKind::ConnectionAborted => picoserve::io::ErrorKind::ConnectionAborted,
            std::io::ErrorKind::NotConnected => picoserve::io::ErrorKind::NotConnected,
            std::io::ErrorKind::AddrInUse => picoserve::io::ErrorKind::AddrInUse,
            std::io::ErrorKind::AddrNotAvailable => picoserve::io::ErrorKind::AddrNotAvailable,
            std::io::ErrorKind::BrokenPipe => picoserve::io::ErrorKind::BrokenPipe,
            std::io::ErrorKind::AlreadyExists => picoserve::io::ErrorKind::AlreadyExists,
            std::io::ErrorKind::InvalidInput => picoserve::io::ErrorKind::InvalidInput,
            std::io::ErrorKind::InvalidData => picoserve::io::ErrorKind::InvalidData,
            std::io::ErrorKind::TimedOut => picoserve::io::ErrorKind::TimedOut,
            std::io::ErrorKind::Interrupted => picoserve::io::ErrorKind::Interrupted,
            std::io::ErrorKind::Unsupported => picoserve::io::ErrorKind::Unsupported,
            std::io::ErrorKind::OutOfMemory => picoserve::io::ErrorKind::OutOfMemory,
            std::io::ErrorKind::WriteZero => picoserve::io::ErrorKind::WriteZero,
            _ => picoserve::io::ErrorKind::Other,
        }
    }
}

//region Socket

/// Non-blocking `std::net` socket. Its deadlines are those of [`StdThreadTimer`]
struct StdThreadSocket<'a> {
    stream: std::net::TcpStream,
    activity: &'a Activity,
}

impl Drop for StdThreadSocket<'_> {
    fn drop(&mut self) {
        self.activity.open.set(self.activity.open.get() - 1);
    }
}

impl picoserve::io::Socket<StdThreadRuntime> for StdThreadSocket<'_> {
    type Error = StdThreadIoError;
    type ReadHalf<'a>
        = StdThreadHalf<'a>
    where
        Self: 'a;
    type WriteHalf<'a>
        = StdThreadHalf<'a>
    where
        Self: 'a;

    fn split(&mut self) -> (Self::ReadHalf<'_>, Self::WriteHalf<'_>) {
        let half = || StdThreadHalf { stream: &self.stream, activity: self.activity };
        (half(), half())
    }

    async fn abort<T: picoserve::Timer<StdThreadRuntime>>(
        self,
        _timeouts: &picoserve::Timeouts,
        _timer: &T,
    ) -> Result<(), picoserve::Error<Self::Error>> {
        self.stream.shutdown(std::net::Shutdown::Both).map_err(|error| picoserve::Error::Write(StdThreadIoError(error)))
    }

    async fn shutdown<T: picoserve::Timer<StdThreadRuntime>>(
        self,
        timeouts: &picoserve::Timeouts,
        timer: &T,
    ) -> Result<(), picoserve::Error<Self::Error>> {
        self.stream.shutdown(std::net::Shutdown::Write).map_err(|error| picoserve::Error::Write(StdThreadIoError(error)))?;

        // The response is written. What the client still sends is read away until it closes, but not for long
        let mut buffer = [0u8; 128];
        let drain = async {
            while when_ready(self.activity, || std::io::Read::read(&mut &self.stream, &mut buffer)).await.map_err(StdThreadIoError)? > 0 {}
            Ok(())
        };
        match timer.run_with_timeout(timeouts.write, drain).await {
            Ok(result) => result.map_err(picoserve::Error::Read),
            Err(_deadline) => Ok(()),
        }
    }
}

/// The read or the write side of a [`StdThreadSocket`]
struct StdThreadHalf<'a> {
    stream: &'a std::net::TcpStream,
    activity: &'a Activity,
}

impl StdThreadHalf<'_> {
    async fn write_all(&mut self, mut bytes: &[u8]) -> Result<(), StdThreadIoError> {
        use picoserve::io::BaseWrite;
        while !bytes.is_empty() {
            let written = self.write(bytes).await?;
            if written == 0 {
                return Err(StdThreadIoError(std::io::ErrorKind::WriteZero.into()));
            }
            bytes = &bytes[written..];
        }
        Ok(())
    }
}

impl picoserve::io::ErrorType for StdThreadHalf<'_> {
    type Error = StdThreadIoError;
}

impl picoserve::io::Read for StdThreadHalf<'_> {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        let mut stream = self.stream;
        when_ready(self.activity, || std::io::Read::read(&mut stream, buf)).await.map_err(StdThreadIoError)
    }
}

impl picoserve::io::BaseWrite for StdThreadHalf<'_> {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        let mut stream = self.stream;
        when_ready(self.activity, || std::io::Write::write(&mut stream, buf)).await.map_err(StdThreadIoError)
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        // A `TcpStream` holds nothing back
        Ok(())
    }
}

impl picoserve::io::Write for StdThreadHalf<'_> {
    async fn write_with<F: FnOnce(picoserve::mem::BorrowedCursor<'_>) -> R, R>(&mut self, f: F) -> Result<R, Self::Error> {
        let mut buffer = [0u8; 1024];
        let mut buffer = picoserve::mem::BorrowedBuffer::new(&mut buffer);
        let output = f(buffer.unfilled());
        self.write_all(buffer.filled()).await?;
        Ok(output)
    }
}

//endregion

//endregion

//endregion

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basis::parallelism::block_on_thread;
    use picoserve::routing::get;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn listener() -> (TcpListener, core::net::SocketAddr) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        (listener, address)
    }

    fn request(address: core::net::SocketAddr) -> TcpStream {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        stream
    }

    fn answer(mut stream: TcpStream) -> std::string::String {
        let mut answer = std::string::String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    fn failure() -> NextConnection {
        Err(std::io::Error::other("no more open files"))
    }

    #[test]
    fn a_failing_accept_is_tried_again_after_a_wait() {
        const FAILURES: usize = 12;
        let (listener, address) = listener();
        let tries = AtomicUsize::new(0);
        let next = || if tries.fetch_add(1, Ordering::SeqCst) < FAILURES { failure() } else { listener.accept() };
        let (requester, requests) = FeagiRequestResponseChannelsAllocBackend::create_channels(REQUEST_QUEUE_CAPACITY);
        let router = picoserve::Router::new().route("/", get(|| async { "here" }));
        std::thread::scope(|scope| {
            // Dropped also when a check fails, which ends the server
            let _requester = requester;
            // Before the server's first try
            let start = Instant::now();
            scope.spawn(|| block_on_thread(run_rest_server(next, requests, Duration::from_millis(50), router)));
            let answer = answer(request(address));
            assert!(answer.starts_with("HTTP/1.1 200 "), "{answer:?}");
            // Each of the 4 slots waits out each of its failures, so 12 of them take 3 waits
            assert!(start.elapsed() >= Duration::from_millis(150), "{:?}", start.elapsed());
        });
    }

    #[test]
    fn a_connection_is_served_while_the_other_slots_wait() {
        let (listener, address) = listener();
        let taken = AtomicUsize::new(0);
        let next = || match taken.load(Ordering::SeqCst) {
            0 => listener.accept().inspect(|_| taken.store(1, Ordering::SeqCst)),
            _ => failure(),
        };
        let (requester, requests) = FeagiRequestResponseChannelsAllocBackend::create_channels(REQUEST_QUEUE_CAPACITY);
        let router = picoserve::Router::new().route("/", get(|| async { "here" }));
        std::thread::scope(|scope| {
            let _requester = requester;
            scope.spawn(|| block_on_thread(run_rest_server(next, requests, Duration::from_secs(2), router)));
            let mut stream = TcpStream::connect(address).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            // The first try is made before the connection is there, the next one a poll interval later
            std::thread::sleep(Duration::from_millis(2500));
            let start = Instant::now();
            stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let answer = answer(stream);
            assert!(answer.starts_with("HTTP/1.1 200 "), "{answer:?}");
            assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        });
    }

    #[test]
    fn stop_and_a_dropped_handle_end_a_server_whose_accept_keeps_failing() {
        for stop in [true, false] {
            for interval in [Duration::ZERO, Duration::from_millis(20)] {
                let (requester, requests) = FeagiRequestResponseChannelsAllocBackend::create_channels(REQUEST_QUEUE_CAPACITY);
                let router = picoserve::Router::new().route("/", get(|| async { "here" }));
                let handle = FeagiStdThreadSpawner.spawn_worker(move || run_rest_server(failure, requests, interval, router)).unwrap();
                let mut server: StdRestServerWorker = FeagiWorker::new(requester, handle);
                std::thread::sleep(Duration::from_millis(100));
                let start = Instant::now();
                if stop {
                    block_on_thread(server.stop()).expect("acknowledges stopping");
                }
                server.join().unwrap();
                assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
            }
        }
    }
}
