//! One connection of an agent to a brain, from finding it to the end of the link. What to do when it ends is up to
//! [`crate::agent`]

use crate::frames::{read_brain_frame, BrainHeader, FrameAreas};
use crate::keys::{motor_key_of_any_brain, registration_key, sensor_key, Key};
use crate::registration::{
    AcceptedRegistration, AgentRegistrationReply, AgentRegistrationRequest, FeagiAgentIdentifier, RegistrationRefusal, StimulatedAreas,
    MAX_REGISTRATION_BYTES, MAX_UNITS_OF_AGENT,
};
use core::time::Duration;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use feagi_basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelReceiveError;
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use feagi_interop::node::feagi_node_id::FeagiNodeID;
use feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use feagi_interop::transport::zenoh::zenoh_worker_builder::{FeagiBuildZenohWorkerError, ZenohStdWorker, ZenohWorkerBuilder, ZenohWorkerRequests};
use feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohQueryReply, ZenohReceiver, ZenohSample, ZenohSender, ZenohWorkerRequestError};
use feagi_io_units::CorticalUnitSpawnRequest;

const DISCOVERY_CAPACITY: usize = 64;
const REPLY_CAPACITY: usize = 4;

/// How many brain frames can wait to be read. Newer ones are dropped when it is full
const BRAIN_FRAME_CAPACITY: usize = 64;

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(2);
const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(5);

/// An agent's place on the network. Kept over registrations, so that none of them starts or stops a worker
pub(crate) struct Node {
    worker: ZenohStdWorker,
    node_id: FeagiNodeID,
    sender: ZenohSender,
    /// Of every brain the node registered with. The session in a frame says which registration it is of
    brain_frames: ZenohReceiver<ZenohSample>,
}

/// What one accepted registration gives
pub(crate) struct Registered {
    pub(crate) sensor_key: Key,
    pub(crate) registration: AcceptedRegistration,
}

impl Node {
    /// Connects to the network and subscribes to the brain frames. Waits for both, and must not be called from a
    /// future of a runtime with only one thread, as Zenoh panics there
    pub(crate) fn open(zenoh_config: ZenohConfiguration) -> Result<Self, ConnectionError> {
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiEmbodimentAgent, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);

        let builder = ZenohWorkerBuilder::new(zenoh_config, flags);
        let node_id = builder.feagi_node_id();
        let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, None)?;
        // Once for the node, as the worker never drops a subscription. Before any registration, so no frame is missed
        let declared = block_on_thread(async {
            let sender = worker.get_sender().await?;
            let key = motor_key_of_any_brain(node_id).as_str().to_owned();
            let brain_frames = worker.declare_subscriber(key, BRAIN_FRAME_CAPACITY).await?;
            Ok::<_, ConnectionError>((sender, brain_frames))
        });
        match declared {
            Ok((sender, brain_frames)) => Ok(Self {
                worker,
                node_id,
                sender,
                brain_frames,
            }),
            Err(error) => {
                stop(worker);
                Err(error)
            }
        }
    }

    /// Finds a brain that accepts bodies and registers with it. May be dropped halfway: the next call asks anew, and
    /// the brain forgets what this node asked before
    pub(crate) async fn register(
        &mut self,
        agent_id: &FeagiAgentIdentifier,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
    ) -> Result<Registered, ConnectionError> {
        let brain = find_first_brain(&mut self.worker, self.node_id).await?;
        let mut request = AgentRegistrationRequest::new(agent_id.clone(), self.node_id, units.clone(), stimulated_areas.clone());
        request.motor_rate_hz = motor_rate_hz;
        let mut buffer = [0; MAX_REGISTRATION_BYTES];
        let payload = request.write(&mut buffer)?.to_vec();
        let replies = self
            .worker
            .query(registration_key(brain).as_str().to_owned(), payload, REGISTRATION_TIMEOUT, REPLY_CAPACITY)
            .await?;
        while let Ok(item) = replies.async_recv().await {
            let Some(ZenohQueryReply::Sample(sample)) = item.into_inner() else {
                continue;
            };
            return match postcard::from_bytes(&sample.payload)? {
                AgentRegistrationReply::Accepted(registration) => Ok(Registered {
                    sensor_key: sensor_key(brain, self.node_id),
                    registration,
                }),
                AgentRegistrationReply::Refused(refusal) => Err(ConnectionError::Refused(refusal)),
            };
        }
        Err(ConnectionError::NoReply)
    }

    /// Never waits. Only fails if the connection was closed, which the missing brain frames show as well
    pub(crate) fn send(&self, key: &Key, frame: &[u8]) {
        let _ = self.sender.send(key, frame.to_vec());
    }

    /// The channel the brain frames arrive on
    pub(crate) fn brain_frames(&self) -> &ZenohReceiver<ZenohSample> {
        &self.brain_frames
    }

    /// Leaves the network, and waits until that is done
    pub(crate) fn stop(self) {
        stop(self.worker);
    }

    /// Ends the worker and leaves the rest of the node, as when the session ends by itself
    #[cfg(test)]
    pub(crate) fn end_worker(&mut self) {
        let _ = block_on_thread(self.worker.stop());
    }
}

pub struct Connection {
    node: Node,
    registered: Registered,
}

impl Connection {
    /// Connects to the network, finds a brain that accepts bodies, and registers. Waits for all of it
    pub fn open(
        zenoh_config: ZenohConfiguration,
        agent_id: &FeagiAgentIdentifier,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
    ) -> Result<Self, ConnectionError> {
        Self::open_with_motor_rate(zenoh_config, agent_id, units, stimulated_areas, None)
    }

    /// Like [`Self::open`], with [`AgentRegistrationRequest::motor_rate_hz`]
    pub fn open_with_motor_rate(
        zenoh_config: ZenohConfiguration,
        agent_id: &FeagiAgentIdentifier,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
    ) -> Result<Self, ConnectionError> {
        let mut node = Node::open(zenoh_config)?;
        match block_on_thread(node.register(agent_id, units, stimulated_areas, motor_rate_hz)) {
            Ok(registered) => Ok(Self { node, registered }),
            Err(error) => {
                node.stop();
                Err(error)
            }
        }
    }

    pub fn registration(&self) -> &AcceptedRegistration {
        &self.registered.registration
    }

    /// Never waits. Only fails if the connection was closed, which the missing brain frames show as well
    pub fn send_sensor_frame(&self, frame: &[u8]) {
        self.node.send(&self.registered.sensor_key, frame);
    }

    /// Reads the next brain frame of this registration, if one is there. Others are left out
    pub fn read_next<Output>(&self, read: impl FnOnce(BrainHeader, FrameAreas<'_>) -> Output) -> Result<Option<Output>, Closed> {
        loop {
            let sample = match FeagiChannelReceiver::try_recv_ref(&self.node.brain_frames) {
                Ok(sample) => sample,
                Err(FeagiChannelReceiveError::ChannelClosed) => return Err(Closed),
                Err(_) => return Ok(None),
            };
            let Some(sample) = &sample.0 else { continue };
            match read_brain_frame(&sample.payload) {
                Ok((header, areas)) if header.session == self.registered.registration.session.get() => return Ok(Some(read(header, areas))),
                _ => continue,
            }
        }
    }

    /// Leaves the network, and waits until that is done
    pub fn close(self) {
        self.node.stop();
    }
}

/// The Zenoh session ended
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

/// Nothing can be done if this fails, and the session is gone either way
fn stop(mut worker: ZenohStdWorker) {
    let _ = block_on_thread(worker.stop());
    let _ = worker.join();
}

/// The first node found that accepts bodies
async fn find_first_brain(worker: &mut ZenohStdWorker, own_node_id: FeagiNodeID) -> Result<FeagiNodeID, ConnectionError> {
    let nodes = worker.find_nodes(DISCOVERY_TIMEOUT, DISCOVERY_CAPACITY).await?;
    while let Ok(item) = nodes.async_recv().await {
        let Some(node) = item.into_inner() else { continue };
        if node.node_id != own_node_id && node.flags.get_roles().get_role(FeagiRole::FeagiBrainEmbodimentEndpoint) {
            return Ok(node.node_id);
        }
    }
    Err(ConnectionError::NoBrainFound)
}

#[allow(clippy::large_enum_variant)] // Only made when a connection fails
#[derive(Debug, thiserror::Error)]
pub enum ConnectionError {
    #[error("The network can't be reached: {0}")]
    Network(#[from] WorkerStartError<FeagiBuildZenohWorkerError>),
    #[error(transparent)]
    Worker(#[from] ZenohWorkerRequestError),
    #[error(transparent)]
    Channel(#[from] FeagiRequestResponseError),
    #[error("A registration message can't be written or read: {0}")]
    Encoding(#[from] postcard::Error),
    #[error("No brain accepting bodies was found")]
    NoBrainFound,
    #[error("The brain did not reply to the registration")]
    NoReply,
    #[error("The brain refused the registration: {0}")]
    Refused(RegistrationRefusal),
}
