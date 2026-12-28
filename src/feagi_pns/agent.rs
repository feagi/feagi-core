use crate::feagi_pns::registration::{registration_key, AgentRegistrationReply, AgentRegistrationRequest, AgentRegistrationResponse, CorticalAreaStreamKey, FeagiAgentIdentifier};
use core::time::Duration;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use crate::feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use crate::feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::{FeagiBuildZenohWorkerError, ZenohStdWorker, ZenohWorkerBuilder, ZenohWorkerRequests};
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohQueryReply, ZenohReceiver, ZenohSample, ZenohWorkerRequestError};

const DISCOVERY_CAPACITY: usize = 64;
const REPLY_CAPACITY: usize = 4;

pub struct FeagiAgentBuilder {
    zenoh_config: ZenohConfiguration,
    agent_id: FeagiAgentIdentifier,
}

impl FeagiAgentBuilder {
    pub fn new(zenoh_config: ZenohConfiguration, agent_id: FeagiAgentIdentifier) -> Self {
        Self { zenoh_config, agent_id }
    }

    /// Connects to the network and announces this node as an agent
    pub fn build(self) -> Result<FeagiAgent, WorkerStartError<FeagiBuildZenohWorkerError>> {
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiEmbodimentAgent, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);

        let builder = ZenohWorkerBuilder::new(self.zenoh_config, flags);
        let node_id = builder.feagi_node_id();
        let (worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, None)?;
        Ok(FeagiAgent { worker, node_id, agent_id: self.agent_id })
    }
}

/// An agent on the network. Owns the program's zenoh worker
pub struct FeagiAgent {
    worker: ZenohStdWorker,
    node_id: FeagiNodeID,
    agent_id: FeagiAgentIdentifier,
}

impl FeagiAgent {
    pub fn node_id(&self) -> FeagiNodeID {
        self.node_id
    }

    pub fn agent_id(&self) -> &FeagiAgentIdentifier {
        &self.agent_id
    }

    /// The first node found that accepts embodiments
    pub async fn find_first_brain(&mut self, timeout: Duration) -> Result<FeagiNodeID, FeagiAgentError> {
        let nodes = self.worker.find_nodes(timeout, DISCOVERY_CAPACITY).await?;
        while let Ok(item) = nodes.async_recv().await {
            let Some(node) = item.into_inner() else { continue };
            if node.node_id != self.node_id && node.flags.get_roles().get_role(FeagiRole::FeagiBrainEmbodimentEndpoint) {
                return Ok(node.node_id);
            }
        }
        Err(FeagiAgentError::NoBrainFound)
    }

    pub async fn register(
        &mut self,
        brain_node_id: FeagiNodeID,
        cortical_units: Vec<CorticalUnitSpawnRequest>,
        timeout: Duration,
    ) -> Result<AgentRegistrationResponse, FeagiAgentError> {
        let request = AgentRegistrationRequest {
            agent_id: self.agent_id.clone(),
            agent_node_id: self.node_id,
            cortical_units,
        };
        let payload = serde_json::to_vec(&request)?;
        let replies = self.worker.query(registration_key(brain_node_id), payload, timeout, REPLY_CAPACITY).await?;
        while let Ok(item) = replies.async_recv().await {
            match item.into_inner() {
                Some(ZenohQueryReply::Sample(sample)) => {
                    return match serde_json::from_slice::<AgentRegistrationReply>(&sample.payload)? {
                        AgentRegistrationReply::Accepted(response) => Ok(response),
                        AgentRegistrationReply::Rejected(reason) => Err(FeagiAgentError::Rejected(reason)),
                    };
                }
                Some(ZenohQueryReply::Error(payload)) => {
                    return Err(FeagiAgentError::BrainError(String::from_utf8_lossy(&payload).into_owned()));
                }
                None => continue,
            }
        }
        Err(FeagiAgentError::NoReply)
    }

    /// The zenoh publisher itself, to publish sensory data on directly
    pub async fn declare_sensory_publisher(&mut self, stream: &CorticalAreaStreamKey) -> Result<zenoh::pubsub::Publisher<'static>, FeagiAgentError> {
        Ok(self.worker.declare_publisher(stream.key.clone()).await?)
    }

    pub async fn subscribe_motor(&mut self, stream: &CorticalAreaStreamKey, capacity: usize) -> Result<ZenohReceiver<ZenohSample>, FeagiAgentError> {
        Ok(self.worker.declare_subscriber(stream.key.clone(), capacity).await?)
    }

    /// Leaves the network and waits for the worker to exit
    pub async fn stop(mut self) -> Result<(), FeagiAgentError> {
        self.worker.stop().await?;
        self.worker.join().map_err(|_| FeagiAgentError::WorkerPanicked)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FeagiAgentError {
    #[error(transparent)]
    Worker(#[from] ZenohWorkerRequestError),
    #[error(transparent)]
    Channel(#[from] FeagiRequestResponseError),
    #[error("Failed to encode or decode a registration message: {0}")]
    Encoding(#[from] serde_json::Error),
    #[error("No FEAGI that accepts bodies was found. Check that the address and port are those for bodies, and that the brain server has finished starting.")]
    NoBrainFound,
    #[error("FEAGI was found, but did not answer this body. Try again in a moment. If that doesn't help, restart FEAGI.")]
    NoReply,
    #[error("The brain rejected the registration: {0}")]
    Rejected(String),
    #[error("The brain failed to process the registration: {0}")]
    BrainError(String),
    #[error("The zenoh worker panicked")]
    WorkerPanicked,
}
