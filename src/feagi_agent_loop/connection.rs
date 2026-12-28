//! One connection of an agent to a brain, from finding it to the end of the link. What to do when it ends is up to
//! [`crate::feagi_agent_loop::agent`]

use crate::feagi_agent_loop::description::{ReadDescriptionError, WriteDescriptionError, MAX_DESCRIBED_REGISTRATION_BYTES};
use crate::feagi_agent_loop::frames::{read_brain_frame, BrainHeader, BrainState, FrameAreas};
use crate::feagi_agent_loop::keys::{brain_frame_keys, motor_key_of_any_brain, registration_key, sensor_key, Key};
use crate::feagi_agent_loop::registration::{
    AcceptedRegistration, AgentRegistrationReply, AgentRegistrationRequest, FeagiAgentIdentifier, RegistrationRefusal, StimulatedAreas,
    MAX_REGISTRATION_BYTES, MAX_UNITS_OF_AGENT,
};
use core::cell::Cell;
use core::time::Duration;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelReceiveError;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use crate::feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::{FeagiBuildZenohWorkerError, ZenohStdWorker, ZenohWorkerBuilder, ZenohWorkerRequests};
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohDiscoveredNode, ZenohQueryReply, ZenohReceiver, ZenohSample, ZenohSender, ZenohWorkerRequest, ZenohWorkerRequestError, ZenohWorkerResponse};
use crate::feagi_io_units::CorticalUnitSpawnRequest;

const DISCOVERY_CAPACITY: usize = 64;
const REPLY_CAPACITY: usize = 4;

/// How many brain frames can wait to be read. Newer ones are dropped when it is full
pub(in crate::feagi_agent_loop) const BRAIN_FRAME_CAPACITY: usize = 64;

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a query stays open. The brain answers when its change of the brain is done, which can take much longer than
/// finding out what to change. A brain that drops the query or leaves ends it at once
const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(4 * 24 * 60 * 60);

pub(in crate::feagi_agent_loop) struct Node {
    /// A handle on the worker's session. Always dropped before the worker: the last handle closes the session where it
    /// is dropped, and Zenoh panics if that is on a runtime with only one thread. So it stays the first field
    sender: ZenohSender,
    worker: ZenohStdWorker,
    node_id: FeagiNodeID,
    /// Of every brain the node registered with. The session in a frame says which registration it is of
    brain_frames: ZenohReceiver<ZenohSample>,
    /// A registration under way. Kept over calls, so that nothing is asked twice and no reply is lost
    asking: Option<Asking>,
    /// The brain that answered the last registration
    brain: Option<FeagiNodeID>,
    confirming: Option<Confirming>,
}

/// A confirmation on its way, sent again until the brain takes it
struct Confirming {
    payload: Vec<u8>,
    state: Confirm,
}

enum Confirm {
    Wanted,
    Started,
    Sent(ZenohReceiver<ZenohQueryReply>),
}

/// How far a request is. The network worker is asked without waiting, so that no thread of a program is held up
enum Asking {
    /// Nodes are still to be asked for
    WantNodes { payload: Vec<u8> },
    AwaitingNodes { payload: Vec<u8> },
    Finding {
        payload: Vec<u8>,
        nodes: ZenohReceiver<ZenohDiscoveredNode>,
    },
    /// A brain was found, and the query is still to be sent
    WantQuery { brain: FeagiNodeID, payload: Vec<u8> },
    AwaitingQuery { brain: FeagiNodeID, payload: Vec<u8> },
    Asked {
        brain: FeagiNodeID,
        payload: Vec<u8>,
        replies: ZenohReceiver<ZenohQueryReply>,
    },
}

impl Asking {
    fn payload(&self) -> &Vec<u8> {
        match self {
            Self::WantNodes { payload }
            | Self::AwaitingNodes { payload }
            | Self::Finding { payload, .. }
            | Self::WantQuery { payload, .. }
            | Self::AwaitingQuery { payload, .. }
            | Self::Asked { payload, .. } => payload,
        }
    }

    /// What the network worker has to be asked for next
    fn request(&self) -> Option<ZenohWorkerRequest> {
        match self {
            Self::WantNodes { .. } | Self::AwaitingNodes { .. } => {
                Some(ZenohWorkerRequest::FindNodes { timeout: DISCOVERY_TIMEOUT, capacity: DISCOVERY_CAPACITY })
            }
            Self::WantQuery { brain, payload } | Self::AwaitingQuery { brain, payload } => Some(ZenohWorkerRequest::Query {
                key: registration_key(*brain).as_str().to_owned(),
                payload: payload.clone(),
                timeout: REGISTRATION_TIMEOUT,
                capacity: REPLY_CAPACITY,
            }),
            Self::Finding { .. } | Self::Asked { .. } => None,
        }
    }
}

/// The outcome of a registration, once there is one
type Outcome = Option<Result<Registered, ConnectionError>>;

/// What one accepted registration gives
pub(in crate::feagi_agent_loop) struct Registered {
    pub(in crate::feagi_agent_loop) sensor_key: Key,
    /// Where the brain writes to this agent
    pub(in crate::feagi_agent_loop) brain_keys: [Key; 2],
    pub(in crate::feagi_agent_loop) registration: AcceptedRegistration,
}

impl Node {
    /// Connects to the network and subscribes to the brain frames. Connecting blocks the thread, and must not happen
    /// on one of a runtime with only one thread, as Zenoh panics there. A future dropped later takes the node with it,
    /// which then leaves the network
    pub(in crate::feagi_agent_loop) async fn open(zenoh_config: ZenohConfiguration) -> Result<Self, ConnectionError> {
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiEmbodimentAgent, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);

        let builder = ZenohWorkerBuilder::new(zenoh_config, flags);
        let node_id = builder.feagi_node_id();
        let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, None)?;
        // Once for the node, as the worker never drops a subscription. Before any registration, so no frame is missed
        let declared = async {
            let sender = worker.get_sender().await?;
            let key = motor_key_of_any_brain(node_id).as_str().to_owned();
            let brain_frames = worker.declare_subscriber(key, BRAIN_FRAME_CAPACITY).await?;
            Ok::<_, ConnectionError>((sender, brain_frames))
        }
        .await;
        match declared {
            Ok((sender, brain_frames)) => Ok(Self {
                worker,
                node_id,
                sender,
                brain_frames,
                asking: None,
                brain: None,
                confirming: None,
            }),
            Err(error) => {
                // The session is closed when the worker answers. Nothing can be done if it doesn't
                let _ = worker.stop().await;
                Err(error)
            }
        }
    }

    /// Finds a brain that accepts bodies and registers with it. May be dropped halfway: the next call with the same
    /// request waits for the reply to it. A brain still works on it as long as the query is open, so it isn't asked again
    #[cfg(any(feature = "raw-connection", test))]
    #[allow(clippy::too_many_arguments)] // The parts of a request
    pub(in crate::feagi_agent_loop) async fn register(
        &mut self,
        agent_uuid: AgentUuidBytes,
        agent_id: Option<&FeagiAgentIdentifier>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
        description: &[u8],
    ) -> Result<Registered, ConnectionError> {
        self.begin(agent_uuid, agent_id, units, stimulated_areas, motor_rate_hz, description)?;
        loop {
            if let Some(outcome) = self.step().await {
                return outcome;
            }
        }
    }

    /// Starts a registration, unless the same request is under way. Never waits for the brain: [`Self::poll`] does the rest
    #[allow(clippy::too_many_arguments)]
    pub(in crate::feagi_agent_loop) fn begin(
        &mut self,
        agent_uuid: AgentUuidBytes,
        agent_id: Option<&FeagiAgentIdentifier>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
        description: &[u8],
    ) -> Result<(), ConnectionError> {
        let mut request = AgentRegistrationRequest::new(agent_uuid, agent_id.cloned(), self.node_id, units.clone(), stimulated_areas.clone());
        request.motor_rate_hz = motor_rate_hz;
        let mut buffer = [0; MAX_REGISTRATION_BYTES];
        let payload = [request.write(&mut buffer)?, description].concat();
        if payload.len() > MAX_DESCRIBED_REGISTRATION_BYTES {
            return Err(WriteDescriptionError::TooLarge.into());
        }
        // Its request would be in the way. It is made again once this is answered
        self.confirming = None;
        // Another request takes the place of the open one, and the brain gives that one up
        if self.asking.as_ref().map(Asking::payload) != Some(&payload) {
            self.asking = Some(Asking::WantNodes { payload });
            // Told to the worker at once. If that fails, `poll` says so
            self.ask_worker().map_or(Ok(()), |outcome| outcome.map(drop))
        } else {
            Ok(())
        }
    }

    /// Goes on telling the brain that registered this what the program was told, without waiting. True once it took it
    pub(in crate::feagi_agent_loop) fn confirm(&mut self, payload: &[u8]) -> bool {
        let Some(brain) = self.brain.filter(|_| self.asking.is_none()) else { return false };
        if self.confirming.as_ref().is_none_or(|confirming| confirming.payload != payload) {
            self.confirming = Some(Confirming { payload: payload.to_vec(), state: Confirm::Wanted });
        }
        let Some(confirming) = self.confirming.as_mut() else { return false };
        match &mut confirming.state {
            Confirm::Wanted => {
                let query = ZenohWorkerRequest::Query {
                    key: registration_key(brain).as_str().to_owned(),
                    payload: payload.to_vec(),
                    timeout: DISCOVERY_TIMEOUT,
                    capacity: REPLY_CAPACITY,
                };
                match self.worker.try_start_request(query) {
                    Ok(()) => confirming.state = Confirm::Started,
                    // The response of a request that was given up is in the way
                    Err(_) => drop(self.worker.try_take_response()),
                }
            }
            Confirm::Started => match self.worker.try_take_response() {
                Ok(None) => {}
                Ok(Some(ZenohWorkerResponse::QueryReplies(replies))) => confirming.state = Confirm::Sent(replies),
                _ => confirming.state = Confirm::Wanted,
            },
            Confirm::Sent(replies) => match FeagiChannelReceiver::try_recv(replies).map_err(FeagiChannelReceiveError::from) {
                Ok(item) => {
                    if matches!(item.into_inner(), Some(ZenohQueryReply::Sample(_))) {
                        self.confirming = None;
                        return true;
                    }
                }
                Err(FeagiChannelReceiveError::ChannelClosed) => confirming.state = Confirm::Wanted,
                Err(_) => {}
            },
        }
        false
    }

    /// Sends what the network worker is to be asked for, if it is free for it
    fn ask_worker(&mut self) -> Outcome {
        let request = match &self.asking {
            Some(asking @ (Asking::WantNodes { .. } | Asking::WantQuery { .. })) => asking.request().expect("a wanted request"),
            _ => return None,
        };
        match self.worker.try_start_request(request) {
            Ok(()) => {
                self.asking = match self.asking.take() {
                    Some(Asking::WantNodes { payload }) => Some(Asking::AwaitingNodes { payload }),
                    Some(Asking::WantQuery { brain, payload }) => Some(Asking::AwaitingQuery { brain, payload }),
                    other => other,
                };
                None
            }
            // The response of a request that was given up is in the way. Thrown away once it is there
            Err(FeagiRequestResponseError::RequestAlreadyOpen) => {
                let _ = self.worker.try_take_response();
                None
            }
            Err(error) => self.over(ZenohWorkerRequestError::from(error).into()),
        }
    }

    fn worker_answered(&mut self, response: ZenohWorkerResponse) -> Outcome {
        match (self.asking.take(), response) {
            (Some(Asking::AwaitingNodes { payload } | Asking::WantNodes { payload }), ZenohWorkerResponse::Nodes(nodes)) => {
                self.asking = Some(Asking::Finding { payload, nodes });
                None
            }
            (
                Some(Asking::AwaitingQuery { brain, payload } | Asking::WantQuery { brain, payload }),
                ZenohWorkerResponse::QueryReplies(replies),
            ) => {
                self.asking = Some(Asking::Asked { brain, payload, replies });
                None
            }
            (_, ZenohWorkerResponse::Failed(error)) => self.over(ZenohWorkerRequestError::Zenoh(error).into()),
            _ => self.over(ZenohWorkerRequestError::UnexpectedResponse.into()),
        }
    }

    pub(in crate::feagi_agent_loop) fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Goes on with the registration as far as it can without waiting
    pub(in crate::feagi_agent_loop) fn poll(&mut self) -> Outcome {
        loop {
            match &self.asking {
                None => return None,
                Some(Asking::WantNodes { .. } | Asking::WantQuery { .. }) => {
                    if let Some(outcome) = self.ask_worker() {
                        return Some(outcome);
                    }
                    if matches!(self.asking, Some(Asking::WantNodes { .. } | Asking::WantQuery { .. })) {
                        return None;
                    }
                }
                Some(Asking::AwaitingNodes { .. } | Asking::AwaitingQuery { .. }) => match self.worker.try_take_response() {
                    Ok(None) => return None,
                    Ok(Some(response)) => {
                        if let Some(outcome) = self.worker_answered(response) {
                            return Some(outcome);
                        }
                    }
                    Err(error) => return self.over(ZenohWorkerRequestError::from(error).into()),
                },
                Some(Asking::Finding { nodes, .. }) => match FeagiChannelReceiver::try_recv(nodes).map_err(FeagiChannelReceiveError::from) {
                    Ok(item) => {
                        if let Some(outcome) = self.found(item.into_inner()) {
                            return Some(outcome);
                        }
                    }
                    Err(FeagiChannelReceiveError::ChannelClosed) => return self.over(ConnectionError::NoBrainFound),
                    Err(_) => return None,
                },
                Some(Asking::Asked { replies, .. }) => match FeagiChannelReceiver::try_recv(replies).map_err(FeagiChannelReceiveError::from) {
                    Ok(item) => {
                        if let Some(outcome) = self.replied(item.into_inner()) {
                            return Some(outcome);
                        }
                    }
                    Err(FeagiChannelReceiveError::ChannelClosed) => return self.over(ConnectionError::NoReply),
                    Err(_) => return None,
                },
            }
        }
    }

    /// Like [`Self::poll`], waiting for the next node or reply
    #[cfg(any(feature = "raw-connection", test))]
    async fn step(&mut self) -> Outcome {
        match &self.asking {
            None => Some(Err(ConnectionError::NoReply)),
            // Waiting is what this is for, so the request is made again if one is open: its response is thrown away
            Some(
                asking @ (Asking::WantNodes { .. } | Asking::AwaitingNodes { .. } | Asking::WantQuery { .. } | Asking::AwaitingQuery { .. }),
            ) => {
                let request = asking.request().expect("a wanted request");
                match self.worker.make_request(request).await {
                    Ok(response) => self.worker_answered(response),
                    Err(error) => self.over(ZenohWorkerRequestError::from(error).into()),
                }
            }
            Some(Asking::Finding { nodes, .. }) => match nodes.async_recv().await {
                Ok(item) => self.found(item.into_inner()),
                Err(_) => self.over(ConnectionError::NoBrainFound),
            },
            Some(Asking::Asked { replies, .. }) => match replies.async_recv().await {
                Ok(item) => self.replied(item.into_inner()),
                Err(_) => self.over(ConnectionError::NoReply),
            },
        }
    }

    fn over(&mut self, error: ConnectionError) -> Outcome {
        self.asking = None;
        Some(Err(error))
    }

    /// Sends the request to the first node found that accepts bodies
    fn found(&mut self, node: Option<ZenohDiscoveredNode>) -> Outcome {
        let node = node?;
        if node.node_id == self.node_id || !node.flags.get_roles().get_role(FeagiRole::FeagiBrainEmbodimentEndpoint) {
            return None;
        }
        let Some(Asking::Finding { payload, .. }) = self.asking.take() else { return None };
        self.asking = Some(Asking::WantQuery { brain: node.node_id, payload });
        None
    }

    fn replied(&mut self, reply: Option<ZenohQueryReply>) -> Outcome {
        let Some(ZenohQueryReply::Sample(sample)) = reply else { return None };
        let Some(Asking::Asked { brain, .. }) = self.asking.take() else { return None };
        self.brain = Some(brain);
        Some(self.answered(brain, &sample.payload))
    }

    fn answered(&self, brain: FeagiNodeID, payload: &[u8]) -> Result<Registered, ConnectionError> {
        match postcard::from_bytes(payload)? {
            AgentRegistrationReply::Accepted(registration) => Ok(Registered {
                sensor_key: sensor_key(brain, self.node_id),
                brain_keys: brain_frame_keys(brain, self.node_id),
                registration,
            }),
            AgentRegistrationReply::Refused(RegistrationRefusal::Description(error)) => Err(ConnectionError::DescriptionRefused(error)),
            AgentRegistrationReply::Refused(refusal) => Err(ConnectionError::Refused(refusal)),
        }
    }

    /// Never waits. Only fails if the connection was closed, which the missing brain frames show as well
    pub(in crate::feagi_agent_loop) fn send(&self, key: &Key, frame: &[u8]) {
        let _ = self.sender.send(key, frame.to_vec());
    }

    /// The channel the brain frames arrive on
    pub(in crate::feagi_agent_loop) fn brain_frames(&self) -> &ZenohReceiver<ZenohSample> {
        &self.brain_frames
    }

    /// Leaves the network, and waits until that is done
    pub(in crate::feagi_agent_loop) fn disconnect(self) {
        let Self { sender, worker, .. } = self;
        drop(sender);
        stop(worker);
    }

    /// Like [`Self::disconnect`], without blocking the thread
    pub(in crate::feagi_agent_loop) async fn disconnect_async(self) {
        let Self { sender, mut worker, .. } = self;
        drop(sender);
        // The worker closes the session before it answers, so there is no thread to wait for
        let _ = worker.stop().await;
    }

    /// Takes brain frames from `frames` in place of the network's
    #[cfg(test)]
    pub(in crate::feagi_agent_loop) fn hear(&mut self, frames: ZenohReceiver<ZenohSample>) {
        self.brain_frames = frames;
    }

    /// Ends the worker and leaves the rest of the node, as when the session ends by itself
    #[cfg(test)]
    pub(in crate::feagi_agent_loop) fn end_worker(&mut self) {
        let _ = block_on_thread(self.worker.stop());
    }
}

/// Gives motor values without asking for permission to move, and doesn't stop anything when the brain is lost. Your program
/// has to do both. For bodies that move, use `FeagiAgent`.
#[cfg(any(feature = "raw-connection", test))]
pub struct Connection {
    node: Node,
    registered: Registered,
    brain_time_ms: Cell<u32>,
}

#[cfg(any(feature = "raw-connection", test))]
impl Connection {
    fn new(node: Node, registered: Registered) -> Self {
        let brain_time_ms = Cell::new(registered.registration.time_ms);
        Self {
            node,
            registered,
            brain_time_ms,
        }
    }
}

#[cfg(any(feature = "raw-connection", test))]
impl Connection {
    /// Connects to the network, finds a brain that accepts bodies, and registers. Waits for all of it.
    /// See [`crate::feagi_agent_loop::agent::FeagiAgent::new`] for the UUID and the list of units
    pub fn open<'a>(
        zenoh_config: ZenohConfiguration,
        agent_uuid: AgentUuidBytes,
        agent_id: impl Into<Option<&'a FeagiAgentIdentifier>>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
    ) -> Result<Self, ConnectionError> {
        Self::open_with_motor_rate(zenoh_config, agent_uuid, agent_id, units, stimulated_areas, None)
    }

    /// Like [`Self::open`], with [`AgentRegistrationRequest::motor_rate_hz`]
    pub fn open_with_motor_rate<'a>(
        zenoh_config: ZenohConfiguration,
        agent_uuid: AgentUuidBytes,
        agent_id: impl Into<Option<&'a FeagiAgentIdentifier>>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
    ) -> Result<Self, ConnectionError> {
        Self::open_described(zenoh_config, agent_uuid, agent_id, units, stimulated_areas, motor_rate_hz, &[])
    }

    /// Like [`Self::open_with_motor_rate`], with what [`write_description`] wrote for the units
    ///
    /// [`write_description`]: crate::feagi_agent_loop::description::write_description
    pub fn open_described<'a>(
        zenoh_config: ZenohConfiguration,
        agent_uuid: AgentUuidBytes,
        agent_id: impl Into<Option<&'a FeagiAgentIdentifier>>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
        description: &[u8],
    ) -> Result<Self, ConnectionError> {
        block_on_thread(async {
            let mut node = Node::open(zenoh_config).await?;
            match node.register(agent_uuid, agent_id.into(), units, stimulated_areas, motor_rate_hz, description).await {
                Ok(registered) => Ok(Self::new(node, registered)),
                Err(error) => {
                    node.disconnect_async().await;
                    Err(error)
                }
            }
        })
    }

    /// The brain's time in the newest frame that was read. What a sensor frame echoes for a value taken now
    pub fn brain_time_ms(&self) -> u32 {
        self.brain_time_ms.get()
    }

    pub fn registration(&self) -> &AcceptedRegistration {
        &self.registered.registration
    }

    /// Never waits. Only fails if the connection was closed, which the missing brain frames show as well
    pub fn send_sensor_frame(&self, frame: &[u8]) {
        self.node.send(&self.registered.sensor_key, frame);
    }

    /// Reads the next brain frame of this registration, if one is there. Others are left out, and so are those that only
    /// say that the brain is there. The areas are those of the frame's own burst, without the repeats of earlier ones
    pub fn read_next<Output>(&self, read: impl FnOnce(BrainHeader, FrameAreas<'_>) -> Output) -> Result<Option<Output>, Closed> {
        loop {
            let sample = match FeagiChannelReceiver::try_recv_ref(&self.node.brain_frames) {
                Ok(sample) => sample,
                Err(FeagiChannelReceiveError::ChannelClosed) => return Err(Closed),
                Err(_) => return Ok(None),
            };
            let Some(sample) = &sample.0 else { continue };
            if !self.registered.brain_keys.iter().any(|key| sample.key == key.as_str()) {
                continue;
            }
            match read_brain_frame(&sample.payload) {
                Ok((header, areas)) if header.session == self.registered.registration.session.get() => {
                    self.brain_time_ms.set(header.time_ms);
                    if !header.has_motor_values && matches!(header.state, BrainState::Running | BrainState::Paused) {
                        continue;
                    }
                    return Ok(Some(read(header, areas)));
                }
                _ => continue,
            }
        }
    }

    /// Leaves the network, and waits until that is done
    pub fn close(self) {
        self.node.disconnect();
    }
}

/// The Zenoh session ended
#[cfg(any(feature = "raw-connection", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

/// Nothing can be done if this fails, and the session is gone either way
fn stop(mut worker: ZenohStdWorker) {
    let _ = block_on_thread(worker.stop());
    let _ = worker.join();
}

const CANT_BE_REACHED: &str = "FEAGI can't be reached. Check that it is running and that the address and port are right. If it runs on another computer, it must accept connections from other devices, and its firewall must let them in.";
const NO_BRAIN_FOUND: &str = "No FEAGI that accepts bodies was found. Check that the address and port are those for bodies, and that the brain server has finished starting.";
const NO_REPLY: &str = "FEAGI was found, but did not answer this body. Try again in a moment. If that doesn't help, restart FEAGI.";
const SET_UP_FAILED: &str = "The connection to FEAGI can't be set up on this device. Try again. If that doesn't help, restart the program.";

/// Only a session that didn't open says that FEAGI is out of reach
fn network_text(error: &WorkerStartError<FeagiBuildZenohWorkerError>) -> &'static str {
    match error {
        WorkerStartError::WorkerError(FeagiBuildZenohWorkerError::FailedToOpenSession(_)) => CANT_BE_REACHED,
        _ => SET_UP_FAILED,
    }
}

#[non_exhaustive]
#[allow(clippy::large_enum_variant)] // Only made when a connection fails
#[derive(Debug, thiserror::Error)]
pub enum ConnectionError {
    #[error("{}", network_text(.0))]
    Network(#[from] WorkerStartError<FeagiBuildZenohWorkerError>),
    #[error("{SET_UP_FAILED}")]
    Worker(#[from] ZenohWorkerRequestError),
    #[error("{SET_UP_FAILED}")]
    Channel(#[from] FeagiRequestResponseError),
    #[error("A message between the agent and FEAGI can't be written or read. Check that the versions of the agent library and FEAGI belong together")]
    Encoding(#[from] postcard::Error),
    #[error("{NO_BRAIN_FOUND}")]
    NoBrainFound,
    #[error("{NO_REPLY}")]
    NoReply,
    #[error("The brain refused the registration: {0}")]
    Refused(RegistrationRefusal),
    #[error(transparent)]
    DescriptionRefused(ReadDescriptionError),
    #[error(transparent)]
    DescriptionNotSent(#[from] WriteDescriptionError),
}

#[cfg(test)]
use crate::test_ports as ports;

#[cfg(test)]
mod tests {
    impl Connection {
        /// Registers again from the same node, without waiting. What is read stays that of the first registration
        pub(crate) fn begin_again(&mut self, agent_uuid: AgentUuidBytes, units: &[CorticalUnitSpawnRequest]) {
            let units = heapless::Vec::from_slice(units).expect("few units");
            self.node.begin(agent_uuid, None, &units, &StimulatedAreas::new(), None, &[]).expect("begun");
            // Waits until it is sent
            while !matches!(self.node.asking, Some(Asking::Asked { .. })) {
                assert!(self.node.poll().is_none(), "no brain");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        /// Like [`Self::begin_again`], and waits for the reply
        pub(crate) fn register_again(&mut self, agent_uuid: AgentUuidBytes, units: &[CorticalUnitSpawnRequest]) -> Result<(), ConnectionError> {
            self.begin_again(agent_uuid, units);
            loop {
                if let Some(outcome) = block_on_thread(self.node.step()) {
                    return outcome.map(drop);
                }
            }
        }

        /// Waits for the reply to what [`Self::begin_again`] asked. The connection is that of the new registration then
        pub(crate) fn finish_again(&mut self) -> Result<(), ConnectionError> {
            loop {
                if let Some(outcome) = block_on_thread(self.node.step()) {
                    let registered = outcome?;
                    self.brain_time_ms.set(registered.registration.time_ms);
                    self.registered = registered;
                    return Ok(());
                }
            }
        }

        /// Returns once the brain has read what was asked before: it answers this only after that
        pub(crate) fn wait_until_read(&mut self) {
            let brain = match &self.node.asking {
                Some(Asking::Asked { brain, .. }) => *brain,
                _ => panic!("nothing was asked"),
            };
            let key = registration_key(brain).as_str().to_owned();
            let replies = block_on_thread(self.node.worker.query(key, vec![0], DISCOVERY_TIMEOUT, REPLY_CAPACITY)).expect("asked");
            let _ = block_on_thread(replies.async_recv()).expect("a reply");
        }
    }

    use super::ports::free_address;
    use super::*;
    use crate::feagi_agent_loop::registration::test_uuid;
    use crate::feagi_io_units::{SensorUnit, Unit};
    use core::future::Future;
    use core::pin::pin;
    use core::task::{Context, Waker};
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use std::time::Instant;

    /// How many agent nodes `observer` sees on the network
    fn agents(observer: &mut ZenohStdWorker) -> usize {
        block_on_thread(async {
            let nodes = observer.find_nodes(DISCOVERY_TIMEOUT, DISCOVERY_CAPACITY).await.expect("the nodes");
            let mut count = 0;
            while let Ok(item) = nodes.async_recv().await {
                let node = item.into_inner();
                count += usize::from(node.is_some_and(|node| node.flags.get_roles().get_role(FeagiRole::FeagiEmbodimentAgent)));
            }
            count
        })
    }

    #[test]
    fn each_failure_to_connect_has_its_own_words() {
        let mut configuration = ZenohConfigurationBuilder::new();
        configuration.set_ws_client_target(free_address());
        let failed = block_on_thread(Node::open(configuration.build().unwrap())).err().expect("nothing listens there");
        assert_eq!(failed.to_string(), CANT_BE_REACHED);
        // The detail stays with the error, without paths of the computer that built it
        let detail = core::error::Error::source(&failed).expect("a detail").to_string();
        assert!(!detail.contains(".rs:"), "{detail}");

        let set_up = "The connection to FEAGI can't be set up on this device. Try again. If that doesn't help, restart the program.";
        assert_eq!(ConnectionError::Network(WorkerStartError::WorkerError(FeagiBuildZenohWorkerError::NodeIDTaken(FeagiNodeID::new_random()))).to_string(), set_up);
        assert_eq!(ConnectionError::Worker(ZenohWorkerRequestError::UnexpectedResponse).to_string(), set_up);
        assert_eq!(ConnectionError::NoBrainFound.to_string(), "No FEAGI that accepts bodies was found. Check that the address and port are those for bodies, and that the brain server has finished starting.");
        assert_eq!(ConnectionError::NoReply.to_string(), "FEAGI was found, but did not answer this body. Try again in a moment. If that doesn't help, restart FEAGI.");
    }

    #[test]
    fn a_request_that_waits_for_its_reply_is_not_sent_again() {
        let address = free_address();
        let mut router = ZenohConfigurationBuilder::new();
        router.set_ws_server_bind(address);
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiBrainEmbodimentEndpoint, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);
        let builder = ZenohWorkerBuilder::new(router.build().expect("settings"), flags);
        let brain_id = builder.feagi_node_id();
        let (mut brain, ()) = builder.build_worker(&FeagiStdThreadSpawner, None).expect("the brain");
        let queries = block_on_thread(brain.declare_queryable(registration_key(brain_id).as_str().to_owned(), 4)).expect("queries");
        let mut client = ZenohConfigurationBuilder::new();
        client.set_ws_client_target(address);
        let mut node = block_on_thread(Node::open(client.build().expect("settings"))).expect("a node");

        let units = heapless::Vec::from_slice(&[CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity))]).unwrap();
        let uuid = test_uuid("waits");
        let stimulated = StimulatedAreas::new();
        let next_query = || {
            let start = Instant::now();
            loop {
                if let Ok(item) = FeagiChannelReceiver::try_recv(&queries) {
                    break item.into_inner().expect("a query");
                }
                assert!(start.elapsed() < Duration::from_secs(20), "no query came");
                std::thread::sleep(Duration::from_millis(1));
            }
        };

        let ask = |node: &mut Node, motor_rate_hz| {
            node.begin(uuid, None, &units, &stimulated, motor_rate_hz, &[]).expect("begun");
            let start = Instant::now();
            while !matches!(node.asking, Some(Asking::Asked { .. })) {
                assert!(node.poll().is_none(), "no brain");
                assert!(start.elapsed() < Duration::from_secs(20), "not asked");
            }
        };
        ask(&mut node, None);
        let query = next_query();
        assert_eq!(AgentRegistrationRequest::read(&query.payload()).expect("a request").0.agent_uuid, uuid);
        {
            // Given up by the program while the brain still works on it
            let mut waiting = pin!(node.register(uuid, None, &units, &stimulated, None, &[]));
            assert!(waiting.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        }
        let refusal = AgentRegistrationReply::Refused(RegistrationRefusal::AgentElsewhere);
        query.reply(postcard::to_allocvec(&refusal).unwrap()).expect("a reply");
        drop(query);
        let outcome = block_on_thread(node.register(uuid, None, &units, &stimulated, None, &[])).err();
        assert!(matches!(outcome, Some(ConnectionError::Refused(RegistrationRefusal::AgentElsewhere))), "{outcome:?}");

        // The reply ended it, so the next call asks anew: the first query it gets is this one. A brain that drops it ends it
        ask(&mut node, Some(5.0));
        let query = next_query();
        assert_eq!(AgentRegistrationRequest::read(&query.payload()).expect("a request").0.motor_rate_hz, Some(5.0));
        drop(query);
        assert!(matches!(block_on_thread(node.register(uuid, None, &units, &stimulated, Some(5.0), &[])), Err(ConnectionError::NoReply)));
        node.disconnect();
        stop(brain);
    }

    #[test]
    fn a_dropped_opening_leaves_no_node_behind() {
        let address = free_address();
        let mut router = ZenohConfigurationBuilder::new();
        router.set_ws_server_bind(address);
        let builder = ZenohWorkerBuilder::new(router.build().expect("settings"), FeagiNodeFlags::new());
        let (mut observer, ()) = builder.build_worker(&FeagiStdThreadSpawner, None).expect("the observer");
        let mut client = ZenohConfigurationBuilder::new();
        client.set_ws_client_target(address);
        let client = client.build().expect("settings");

        // The network learns of a node a moment after it connected
        let mut wait_for_agents = |expected| {
            let start = Instant::now();
            while agents(&mut observer) != expected {
                assert!(start.elapsed() < Duration::from_secs(10), "not {expected} agents");
            }
        };
        let node = block_on_thread(Node::open(client.clone())).expect("a node");
        wait_for_agents(1);
        node.disconnect();
        wait_for_agents(0);

        {
            let mut opening = pin!(Node::open(client));
            // Connected, and waiting for the worker's answer
            assert!(opening.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        }
        wait_for_agents(0);
        stop(observer);
    }
}
