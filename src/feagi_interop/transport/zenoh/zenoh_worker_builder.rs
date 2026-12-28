use core::net::SocketAddr;
use crate::basis::{feagi_debug, feagi_warn};
use crate::basis::observability::component;
use crate::feagi_interop::transport::start_errors::cant_listen;
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::without_places;
use crate::feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use crate::feagi_interop::node::feagi_node_id::{Base64EncodedFeagiNodeID, FeagiNodeID};
use crate::feagi_interop::transport::zenoh::zenoh_configuration::{ZenohConfiguration, ZenohConfigurationBackend};
use crate::feagi_interop::transport::zenoh::zenoh_liveliness_path::{FeagiNodeLivelinessPath, FeagiNodeLivelinessPathConfigurables};
use crate::feagi_interop::transport::zenoh::zenoh_std::configuration_backend::ZenohStdConfigurationBackend;
use crate::feagi_interop::transport::zenoh::zenoh_std::zenoh_configuration_builder::error::ZenohConfigBuildError;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use crate::basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use zenoh::Wait;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::feagi_interop::transport::zenoh::zenoh_liveliness_path::ALL_NODES_WILDCARD_KEY;
use crate::feagi_interop::transport::zenoh::zenoh_published_stream::ZenohPublishedStream;
use core::ops::ControlFlow;
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{
    ZenohDiscoveredNode, ZenohIncomingQuery, ZenohItem, ZenohNodeChange, ZenohQueryReply, ZenohReceiver, ZenohSample, ZenohSender, ZenohTransmitter,
    ZenohWorkerRequest, ZenohWorkerRequestError, ZenohWorkerResponse,
};
// TODO reconsider how we are doing this. A force connection block? vs scouting?
// TODO common trait to unite seperation?
// TODO std / no-std seperation, other feature seperation

/// Requests queued for the zenoh worker
const REQUEST_QUEUE_CAPACITY: usize = 8;

/// How long a worker publishing a stream sleeps when there is neither a request nor anything to
/// publish. Bounds how late both are handled
const STREAM_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_millis(1);

/// How long to wait for the network to answer whether the node ID is already taken
const NODE_ID_CHECK_TIMEOUT: core::time::Duration = core::time::Duration::from_secs(2);

pub struct ZenohWorkerBuilder {
    feagi_node_id: FeagiNodeID,
    zenoh_config: ZenohConfiguration,
    flags: FeagiNodeFlags,
}

impl ZenohWorkerBuilder {

    pub fn new(zenoh_config: ZenohConfiguration, flags: FeagiNodeFlags) -> Self {
        Self {
            feagi_node_id: FeagiNodeID::new_random(),
            zenoh_config,
            flags
        }
    }

    // TODO specific node id override

    /// The ID the node announces itself with
    pub fn feagi_node_id(&self) -> FeagiNodeID {
        self.feagi_node_id
    }

}

/// The zenoh worker (std). Holds the zenoh session and the node's liveliness token for as long as
/// it runs
pub type ZenohStdWorker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, ZenohWorkerRequest, ZenohWorkerResponse>;

impl FeagiWorkerBuilder<FeagiStdThreadSpawner> for ZenohWorkerBuilder {
    type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;
    /// A channel to publish from, if any
    type BuildInputs = Option<ZenohPublishedStream>;
    type BuildOutputs = ();
    type RequiredChannelPairs = ();
    type WorkerCommandHandler = ZenohCommandHandler;
    type WorkerStartError = FeagiBuildZenohWorkerError;

    /// Opens the zenoh session, checks no other node has the same ID, and declares the node's
    /// liveliness token (and publisher, if given a stream), all on the calling thread so failures are
    /// returned here. Then starts the worker thread, which holds them
    fn build_worker(self, spawner: &FeagiStdThreadSpawner, stream: Self::BuildInputs) -> Result<(ZenohStdWorker, Self::BuildOutputs), WorkerStartError<Self::WorkerStartError>> {
        let tcp = self.zenoh_config.ws_server_bind();
        #[cfg(feature = "zenoh_udp")]
        let udp = self.zenoh_config.udp_server_bind();
        #[cfg(not(feature = "zenoh_udp"))]
        let udp = None;
        let zenoh_config = ZenohStdConfigurationBackend::build_zenoh_config(self.zenoh_config)
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;
        // The sync API runs on zenoh's own runtime, so it works on threads without one
        let session = zenoh::open(zenoh_config).wait().map_err(|error| WorkerStartError::WorkerError(open_failure(error, tcp, udp)))?;

        let liveliness_configurables = FeagiNodeLivelinessPathConfigurables::new(self.feagi_node_id);
        let replies = session
            .liveliness()
            .get(FeagiNodeLivelinessPath::wildcard_key(&liveliness_configurables).as_str())
            .timeout(NODE_ID_CHECK_TIMEOUT)
            .wait()
            .map_err(|error| WorkerStartError::WorkerError(FeagiBuildZenohWorkerError::FailedToCheckNodeID(error)))?;
        // Ends once the query is answered or times out
        while let Ok(reply) = replies.recv() {
            let Ok(sample) = reply.result() else { continue };
            if FeagiNodeLivelinessPath::parse_key(&liveliness_configurables, sample.key_expr().as_str()).is_some() {
                return Err(WorkerStartError::WorkerError(FeagiBuildZenohWorkerError::NodeIDTaken(self.feagi_node_id)));
            }
        }

        let token = session
            .liveliness()
            .declare_token(FeagiNodeLivelinessPath::key(&liveliness_configurables, self.flags).as_str())
            .wait()
            .map_err(|error| WorkerStartError::WorkerError(FeagiBuildZenohWorkerError::FailedToDeclareLivelinessToken(error)))?;

        let stream = match stream {
            Some(ZenohPublishedStream { key, take_newest }) => {
                let publisher = session
                    .declare_publisher(key)
                    .congestion_control(zenoh::qos::CongestionControl::Drop)
                    .wait()
                    .map_err(|error| WorkerStartError::WorkerError(FeagiBuildZenohWorkerError::FailedToDeclarePublisher(error)))?;
                Some((publisher, take_newest))
            }
            None => None,
        };

        let (requester, requests) = FeagiRequestResponseChannelsAllocBackend::create_channels(REQUEST_QUEUE_CAPACITY);
        let handle = spawner.spawn_worker(move || run_zenoh_worker(requests, session, token, stream))?;
        Ok((FeagiWorker::new(requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {
        ()
    }
}

/// Holds the session, token, and everything declared through it. Stopping withdraws the token and
/// closes the session, so other nodes see this node leave before the stop is acknowledged
pub struct ZenohCommandHandler {
    session: zenoh::Session,
    token: Option<zenoh::liveliness::LivelinessToken>,
    subscribers: Vec<zenoh::pubsub::Subscriber<()>>,
    queryables: Vec<zenoh::query::Queryable<()>>,
}

impl ZenohCommandHandler {
    fn handle(&mut self, request: ZenohWorkerRequest) -> Result<ZenohWorkerResponse, zenoh::Error> {
        match request {
            ZenohWorkerRequest::FindNodes { timeout, capacity } => {
                let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(capacity);
                self.session
                    .liveliness()
                    .get(ALL_NODES_WILDCARD_KEY)
                    .timeout(timeout)
                    .callback(move |reply| {
                        let Ok(sample) = reply.result() else { return };
                        if let Some((node_id, flags)) = FeagiNodeLivelinessPath::parse_any_key(sample.key_expr().as_str()) {
                            forward(&transmitter, ZenohDiscoveredNode { node_id, flags });
                        }
                    })
                    .wait()?;
                Ok(ZenohWorkerResponse::Nodes(receiver))
            }
            ZenohWorkerRequest::Query { key, payload, timeout, capacity } => {
                let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(capacity);
                self.session
                    .get(key)
                    .payload(payload)
                    .timeout(timeout)
                    .callback(move |reply| {
                        let reply = match reply.result() {
                            Ok(sample) => ZenohQueryReply::Sample(to_sample(sample)),
                            Err(error) => ZenohQueryReply::Error(error.payload().to_bytes().into_owned()),
                        };
                        forward(&transmitter, reply);
                    })
                    .wait()?;
                Ok(ZenohWorkerResponse::QueryReplies(receiver))
            }
            ZenohWorkerRequest::DeclareQueryable { key, capacity } => {
                let (transmitter, receiver): (ZenohTransmitter<ZenohIncomingQuery>, ZenohReceiver<ZenohIncomingQuery>) = FeagiChannelAllocBuilder::create_channels(capacity);
                let queryable = self
                    .session
                    .declare_queryable(key)
                    .callback(move |query| forward(&transmitter, ZenohIncomingQuery::new(query)))
                    .wait()?;
                self.queryables.push(queryable);
                Ok(ZenohWorkerResponse::Queryable(receiver))
            }
            ZenohWorkerRequest::DeclareSubscriber { key, capacity } => {
                let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(capacity);
                let subscriber = self
                    .session
                    .declare_subscriber(key)
                    .callback(move |sample| forward(&transmitter, to_sample(&sample)))
                    .wait()?;
                self.subscribers.push(subscriber);
                Ok(ZenohWorkerResponse::Subscriber(receiver))
            }
            ZenohWorkerRequest::DeclarePublisher { key } => {
                Ok(ZenohWorkerResponse::Publisher(self.session.declare_publisher(key).wait()?))
            }
            ZenohWorkerRequest::WatchNodes { capacity } => {
                let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(capacity);
                let subscriber = self
                    .session
                    .liveliness()
                    .declare_subscriber(ALL_NODES_WILDCARD_KEY)
                    .history(true)
                    .callback(move |sample| {
                        if let Some((node_id, _)) = FeagiNodeLivelinessPath::parse_any_key(sample.key_expr().as_str()) {
                            forward(&transmitter, ZenohNodeChange { node_id, is_there: sample.kind() == zenoh::sample::SampleKind::Put });
                        }
                    })
                    .wait()?;
                self.subscribers.push(subscriber);
                Ok(ZenohWorkerResponse::NodeChanges(receiver))
            }
            ZenohWorkerRequest::GetSender => Ok(ZenohWorkerResponse::Sender(ZenohSender::new(self.session.clone()))),
        }
    }
}

/// Dropped if the channel is full or its receiver is gone
fn forward<T>(transmitter: &ZenohTransmitter<T>, item: T) {
    let _ = transmitter.try_send(ZenohItem(Some(item)));
}

fn to_sample(sample: &zenoh::sample::Sample) -> ZenohSample {
    ZenohSample {
        key: sample.key_expr().as_str().to_string(),
        payload: sample.payload().to_bytes().into_owned(),
        came: std::time::Instant::now(),
    }
}

impl FeagiWorkerCommandProcessor for ZenohCommandHandler {
    type CustomRequest = ZenohWorkerRequest;
    type CustomResponse = ZenohWorkerResponse;

    async fn on_stop(&mut self) {
        // Nothing to do if these fail, the node is leaving either way
        self.subscribers.clear();
        self.queryables.clear();
        if let Some(token) = self.token.take() {
            let _ = token.undeclare().wait();
        }
        let _ = self.session.close().wait();
    }

    async fn on_custom(&mut self, request: ZenohWorkerRequest) -> ZenohWorkerResponse {
        self.handle(request).unwrap_or_else(ZenohWorkerResponse::Failed)
    }
}

/// Answers commands, and publishes the stream if there is one, until stopped or the worker handle is
/// dropped. Dropping the session and token on exit closes and withdraws them if `Stop` never came
async fn run_zenoh_worker(
    requests: FeagiResponderAlloc<FeagiWorkerRequest<ZenohWorkerRequest>, FeagiWorkerResponse<ZenohWorkerResponse>>,
    session: zenoh::Session,
    token: zenoh::liveliness::LivelinessToken,
    stream: Option<(zenoh::pubsub::Publisher<'static>, Box<dyn FnMut() -> Option<Vec<u8>> + Send>)>,
) {
    let handler = ZenohCommandHandler { session, token: Some(token), subscribers: Vec::new(), queryables: Vec::new() };
    let mut commands = FeagiWorkerCommandRouter::new(handler, requests);
    let Some((publisher, mut take_newest)) = stream else {
        commands.run_until_stopped().await;
        return;
    };

    while let ControlFlow::Continue(handled_command) = commands.try_handle_next().await {
        let payload = take_newest();
        if !handled_command && payload.is_none() {
            std::thread::sleep(STREAM_POLL_INTERVAL);
        }
        if let Some(payload) = payload {
            // Only fails if the session closed, in which case nobody can be reached anyway
            let _ = publisher.put(payload).wait();
        }
    }
}

/// Typed requests on the zenoh worker
pub trait ZenohWorkerRequests {
    async fn find_nodes(&mut self, timeout: core::time::Duration, capacity: usize) -> Result<ZenohReceiver<ZenohDiscoveredNode>, ZenohWorkerRequestError>;
    async fn query(&mut self, key: String, payload: Vec<u8>, timeout: core::time::Duration, capacity: usize) -> Result<ZenohReceiver<ZenohQueryReply>, ZenohWorkerRequestError>;
    async fn declare_queryable(&mut self, key: String, capacity: usize) -> Result<ZenohReceiver<ZenohIncomingQuery>, ZenohWorkerRequestError>;
    async fn declare_subscriber(&mut self, key: String, capacity: usize) -> Result<ZenohReceiver<ZenohSample>, ZenohWorkerRequestError>;
    /// Returns the zenoh publisher itself. See [`ZenohWorkerResponse::Publisher`]
    async fn declare_publisher(&mut self, key: String) -> Result<zenoh::pubsub::Publisher<'static>, ZenohWorkerRequestError>;
    async fn watch_nodes(&mut self, capacity: usize) -> Result<ZenohReceiver<ZenohNodeChange>, ZenohWorkerRequestError>;
    async fn get_sender(&mut self) -> Result<ZenohSender, ZenohWorkerRequestError>;
}

macro_rules! expect_response {
    ($worker:expr, $request:expr, $variant:ident) => {
        match $worker.make_request($request).await? {
            ZenohWorkerResponse::$variant(value) => Ok(value),
            ZenohWorkerResponse::Failed(error) => Err(ZenohWorkerRequestError::Zenoh(error)),
            _ => Err(ZenohWorkerRequestError::UnexpectedResponse),
        }
    };
}

impl ZenohWorkerRequests for ZenohStdWorker {
    async fn find_nodes(&mut self, timeout: core::time::Duration, capacity: usize) -> Result<ZenohReceiver<ZenohDiscoveredNode>, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::FindNodes { timeout, capacity }, Nodes)
    }

    async fn query(&mut self, key: String, payload: Vec<u8>, timeout: core::time::Duration, capacity: usize) -> Result<ZenohReceiver<ZenohQueryReply>, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::Query { key, payload, timeout, capacity }, QueryReplies)
    }

    async fn declare_queryable(&mut self, key: String, capacity: usize) -> Result<ZenohReceiver<ZenohIncomingQuery>, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::DeclareQueryable { key, capacity }, Queryable)
    }

    async fn declare_subscriber(&mut self, key: String, capacity: usize) -> Result<ZenohReceiver<ZenohSample>, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::DeclareSubscriber { key, capacity }, Subscriber)
    }

    async fn declare_publisher(&mut self, key: String) -> Result<zenoh::pubsub::Publisher<'static>, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::DeclarePublisher { key }, Publisher)
    }

    async fn watch_nodes(&mut self, capacity: usize) -> Result<ZenohReceiver<ZenohNodeChange>, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::WatchNodes { capacity }, NodeChanges)
    }

    async fn get_sender(&mut self) -> Result<ZenohSender, ZenohWorkerRequestError> {
        expect_response!(self, ZenohWorkerRequest::GetSender, Sender)
    }
}


/// Why the session didn't open. A node that listens tries each address once more, to learn which can't be had and why
fn open_failure(error: zenoh::Error, tcp: Option<SocketAddr>, udp: Option<SocketAddr>) -> FeagiBuildZenohWorkerError {
    let Some(first) = tcp.map(|address| (address, "bodies")).or(udp.map(|address| (address, "small boards"))) else {
        feagi_debug!(component::NETWORK, "Opening the network session failed: {}", without_places(&error));
        return FeagiBuildZenohWorkerError::FailedToOpenSession(error);
    };
    let refused = tcp
        .and_then(|address| std::net::TcpListener::bind(address).err().map(|cause| (address, "bodies", cause)))
        .or_else(|| udp.and_then(|address| std::net::UdpSocket::bind(address).err().map(|cause| (address, "small boards", cause))));
    let (address, port_for, source) = match refused {
        Some((address, port_for, cause)) => (address, port_for, Some(cause)),
        None => (first.0, first.1, None),
    };
    feagi_warn!(component::NETWORK, "Listening on {} failed: {}", address, without_places(&error));
    FeagiBuildZenohWorkerError::CantListen { address, port_for, source }
}

#[non_exhaustive]
#[derive(thiserror::Error, Debug)]
pub enum FeagiBuildZenohWorkerError {
    #[error("{}", cant_listen(*.address, .port_for, .source.as_ref().map(std::io::Error::kind)))]
    CantListen { address: SocketAddr, port_for: &'static str, source: Option<std::io::Error> },
    #[error("Zenoh configuration is invalid: {0}")]
    InvalidConfiguration(#[from] ZenohConfigBuildError),
    #[error("Zenoh session failed to open: {}", without_places(.0))]
    FailedToOpenSession(zenoh::Error),
    #[error("Failed to check whether the node ID is taken: {}", without_places(.0))]
    FailedToCheckNodeID(zenoh::Error),
    #[error("Another node already has the node ID {}", Base64EncodedFeagiNodeID::from(.0))]
    NodeIDTaken(FeagiNodeID),
    #[error("Failed to declare the liveliness token: {}", without_places(.0))]
    FailedToDeclareLivelinessToken(zenoh::Error),
    #[error("Failed to declare the publisher of a stream: {}", without_places(.0))]
    FailedToDeclarePublisher(zenoh::Error),
    #[error("Zenoh worker failed to start: {0}")]
    FailedToStartWorker(#[from] FeagiWorkerSpawnError),
}
