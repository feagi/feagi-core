//! Brain side of registration. Routes registration queries arriving on the program's zenoh worker to
//! a callback, without a worker of its own

use crate::feagi_pns::registration::{registration_key, AgentRegistrationReply, AgentRegistrationRequest};
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::{ZenohStdWorker, ZenohWorkerRequests};
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohIncomingQuery, ZenohReceiver, ZenohWorkerRequestError};

pub struct BrainRegistrationRouter {
    queries: ZenohReceiver<ZenohIncomingQuery>,
}

impl BrainRegistrationRouter {
    /// Declares the registration queryable of the brain `brain_node_id` on `worker`
    pub async fn declare(worker: &mut ZenohStdWorker, brain_node_id: FeagiNodeID, capacity: usize) -> Result<Self, ZenohWorkerRequestError> {
        let queries = worker.declare_queryable(registration_key(brain_node_id), capacity).await?;
        Ok(Self { queries })
    }

    /// Waits for the next registration request and replies with what `callback` returns
    pub async fn route_next<F: FnOnce(AgentRegistrationRequest) -> AgentRegistrationReply>(&self, callback: F) -> Result<(), BrainRegistrationError> {
        let item = self.queries.async_recv().await.map_err(|_| BrainRegistrationError::Closed)?;
        let Some(query) = item.into_inner() else { return Ok(()) };
        let reply = match serde_json::from_slice::<AgentRegistrationRequest>(&query.payload()) {
            Ok(request) => callback(request),
            Err(error) => AgentRegistrationReply::Rejected(format!("Invalid registration request: {error}")),
        };
        let payload = serde_json::to_vec(&reply)?;
        query.reply(payload).map_err(BrainRegistrationError::Zenoh)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BrainRegistrationError {
    #[error("The zenoh worker stopped")]
    Closed,
    #[error("Failed to encode the registration reply: {0}")]
    Encoding(#[from] serde_json::Error),
    #[error("Failed to reply: {0}")]
    Zenoh(zenoh::Error),
}
