use core::time::Duration;
use crate::node::feagi_node_flags::FeagiNodeFlags;
use crate::node::feagi_node_id::FeagiNodeID;
use feagi_basis::parallelism::feagi_channel::recycling::{Recyclable, RecyclableRecyclePolicy};
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use zenoh::Wait;

/// An item received from zenoh. Always `Some` once received, `None` only while unused in a channel
pub struct ZenohItem<T>(pub Option<T>);

impl<T> ZenohItem<T> {
    pub fn into_inner(self) -> Option<T> {
        self.0
    }
}

impl<T> Recyclable for ZenohItem<T> {
    fn new_for_recycler() -> Self {
        Self(None)
    }

    fn recycle_self(&mut self) {
        self.0 = None;
    }
}

/// The receiving end of a channel zenoh delivers into from its own threads
pub type ZenohReceiver<T> = thingbuf::mpsc::Receiver<ZenohItem<T>, RecyclableRecyclePolicy<ZenohItem<T>>>;

pub(crate) type ZenohTransmitter<T> = thingbuf::mpsc::Sender<ZenohItem<T>, RecyclableRecyclePolicy<ZenohItem<T>>>;

/// A node found on the network
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZenohDiscoveredNode {
    pub node_id: FeagiNodeID,
    pub flags: FeagiNodeFlags,
}

/// Data received on a key
#[derive(Debug, Clone)]
pub struct ZenohSample {
    pub key: String,
    pub payload: Vec<u8>,
}

/// A reply to a query
#[derive(Debug, Clone)]
pub enum ZenohQueryReply {
    Sample(ZenohSample),
    Error(Vec<u8>),
}

/// A query received by a queryable. Can be replied to from any thread
pub struct ZenohIncomingQuery {
    query: zenoh::query::Query,
}

impl ZenohIncomingQuery {
    pub(crate) fn new(query: zenoh::query::Query) -> Self {
        Self { query }
    }

    pub fn key(&self) -> &str {
        self.query.key_expr().as_str()
    }

    pub fn payload(&self) -> Vec<u8> {
        self.query.payload().map(|payload| payload.to_bytes().into_owned()).unwrap_or_default()
    }

    pub fn reply(&self, payload: Vec<u8>) -> Result<(), zenoh::Error> {
        self.query.reply(self.query.key_expr().clone(), payload).wait()
    }

    pub fn reply_error(&self, payload: Vec<u8>) -> Result<(), zenoh::Error> {
        self.query.reply_err(payload).wait()
    }
}

/// Requests the zenoh worker answers. `capacity` is how many items the returned channel holds
/// before zenoh drops new ones
pub enum ZenohWorkerRequest {
    /// Every node on the network, closing once `timeout` elapses
    FindNodes { timeout: Duration, capacity: usize },
    /// Sends a query, the replies closing once answered or `timeout` elapses
    Query { key: String, payload: Vec<u8>, timeout: Duration, capacity: usize },
    DeclareQueryable { key: String, capacity: usize },
    DeclareSubscriber { key: String, capacity: usize },
    DeclarePublisher { key: String },
}

pub enum ZenohWorkerResponse {
    Nodes(ZenohReceiver<ZenohDiscoveredNode>),
    QueryReplies(ZenohReceiver<ZenohQueryReply>),
    Queryable(ZenohReceiver<ZenohIncomingQuery>),
    Subscriber(ZenohReceiver<ZenohSample>),
    /// The zenoh publisher itself, not a channel into the worker. Publishing with it goes straight
    /// onto the session from the calling thread, without a hop through the worker. It stays
    /// usable for as long as the session is open, and fails to publish once the worker stops
    Publisher(zenoh::pubsub::Publisher<'static>),
    Failed(zenoh::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ZenohWorkerRequestError {
    #[error(transparent)]
    Channel(#[from] FeagiRequestResponseError),
    #[error("Zenoh failed: {0}")]
    Zenoh(zenoh::Error),
    #[error("The zenoh worker replied with an unexpected response")]
    UnexpectedResponse,
}
