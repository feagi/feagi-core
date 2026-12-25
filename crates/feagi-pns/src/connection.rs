//! One connection of an agent to a brain, from finding it to the end of the link. What to do when it ends is up to
//! [`crate::agent`]

use crate::description::{ReadDescriptionError, WriteDescriptionError, MAX_DESCRIBED_REGISTRATION_BYTES};
use crate::frames::{read_brain_frame, BrainHeader, FrameAreas};
use crate::keys::{motor_key, registration_key, sensor_key, Key};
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

pub struct Connection {
    worker: ZenohStdWorker,
    sender: ZenohSender,
    brain_frames: ZenohReceiver<ZenohSample>,
    sensor_key: Key,
    registration: AcceptedRegistration,
}

impl Connection {
    /// Connects to the network, finds a brain that accepts bodies, and registers. Waits for all of it
    pub fn open<'a>(
        zenoh_config: ZenohConfiguration,
        agent_id: impl Into<Option<&'a FeagiAgentIdentifier>>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
    ) -> Result<Self, ConnectionError> {
        Self::open_described(zenoh_config, agent_id, units, stimulated_areas, None, &[])
    }

    /// Like [`Self::open`], with [`AgentRegistrationRequest::motor_rate_hz`]
    pub fn open_with_motor_rate<'a>(
        zenoh_config: ZenohConfiguration,
        agent_id: impl Into<Option<&'a FeagiAgentIdentifier>>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
    ) -> Result<Self, ConnectionError> {
        Self::open_described(zenoh_config, agent_id, units, stimulated_areas, motor_rate_hz, &[])
    }

    /// Like [`Self::open_with_motor_rate`], with what [`write_description`] wrote for the units
    ///
    /// [`write_description`]: crate::description::write_description
    pub fn open_described<'a>(
        zenoh_config: ZenohConfiguration,
        agent_id: impl Into<Option<&'a FeagiAgentIdentifier>>,
        units: &heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: &StimulatedAreas,
        motor_rate_hz: Option<f32>,
        description: &[u8],
    ) -> Result<Self, ConnectionError> {
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiEmbodimentAgent, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);

        let builder = ZenohWorkerBuilder::new(zenoh_config, flags);
        let node_id = builder.feagi_node_id();
        let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, None)?;
        let mut request = AgentRegistrationRequest::new(agent_id.into().cloned(), node_id, units.clone(), stimulated_areas.clone());
        request.motor_rate_hz = motor_rate_hz;
        match block_on_thread(Self::register(&mut worker, request, description)) {
            Ok((sender, brain_frames, sensor_key, registration)) => Ok(Self {
                worker,
                sender,
                brain_frames,
                sensor_key,
                registration,
            }),
            Err(error) => {
                stop(worker);
                Err(error)
            }
        }
    }

    async fn register(
        worker: &mut ZenohStdWorker,
        request: AgentRegistrationRequest,
        description: &[u8],
    ) -> Result<(ZenohSender, ZenohReceiver<ZenohSample>, Key, AcceptedRegistration), ConnectionError> {
        let mut buffer = [0; MAX_REGISTRATION_BYTES];
        let payload = [request.write(&mut buffer)?, description].concat();
        if payload.len() > MAX_DESCRIBED_REGISTRATION_BYTES {
            return Err(WriteDescriptionError::TooLarge.into());
        }
        let node_id = request.agent_node_id;
        let brain = find_first_brain(worker, node_id).await?;
        let sender = worker.get_sender().await?;
        // Before registering, so that no frame is missed
        let brain_frames = worker
            .declare_subscriber(motor_key(brain, node_id).as_str().to_owned(), BRAIN_FRAME_CAPACITY)
            .await?;

        let replies = worker
            .query(registration_key(brain).as_str().to_owned(), payload, REGISTRATION_TIMEOUT, REPLY_CAPACITY)
            .await?;
        while let Ok(item) = replies.async_recv().await {
            let Some(ZenohQueryReply::Sample(sample)) = item.into_inner() else {
                continue;
            };
            return match postcard::from_bytes(&sample.payload)? {
                AgentRegistrationReply::Accepted(registration) => Ok((sender, brain_frames, sensor_key(brain, node_id), registration)),
                AgentRegistrationReply::Refused(RegistrationRefusal::Description(error)) => Err(ConnectionError::DescriptionRefused(error)),
                AgentRegistrationReply::Refused(refusal) => Err(ConnectionError::Refused(refusal)),
            };
        }
        Err(ConnectionError::NoReply)
    }

    pub fn registration(&self) -> &AcceptedRegistration {
        &self.registration
    }

    /// Never waits. Only fails if the connection was closed, which the missing brain frames show as well
    pub fn send_sensor_frame(&self, frame: &[u8]) {
        let _ = self.sender.send(&self.sensor_key, frame.to_vec());
    }

    /// Reads the next brain frame of this registration, if one is there. Others are left out
    pub fn read_next<Output>(&self, read: impl FnOnce(BrainHeader, FrameAreas<'_>) -> Output) -> Result<Option<Output>, Closed> {
        loop {
            let sample = match FeagiChannelReceiver::try_recv_ref(&self.brain_frames) {
                Ok(sample) => sample,
                Err(FeagiChannelReceiveError::ChannelClosed) => return Err(Closed),
                Err(_) => return Ok(None),
            };
            let Some(sample) = &sample.0 else { continue };
            match read_brain_frame(&sample.payload) {
                Ok((header, areas)) if header.session == self.registration.session.get() => return Ok(Some(read(header, areas))),
                _ => continue,
            }
        }
    }

    /// Leaves the network, and waits until that is done
    pub fn close(self) {
        stop(self.worker);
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
    #[error(transparent)]
    DescriptionRefused(ReadDescriptionError),
    #[error(transparent)]
    DescriptionNotSent(#[from] WriteDescriptionError),
}
