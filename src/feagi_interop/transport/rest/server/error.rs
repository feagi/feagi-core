use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use thiserror::Error;
#[cfg(feature = "std")]
use crate::feagi_interop::transport::start_errors::cant_listen;

#[non_exhaustive]
#[derive(Error, Debug)]
pub enum FeagiRestServerError {
    #[cfg(feature = "std")]
    #[error("{}", cant_listen(*.address, "apps", Some(.source.kind())))]
    FailedToBindToSocket { address: core::net::SocketAddr, source: std::io::Error },
    #[error("Server failed to configure its socket!")]
    FailedToConfigureSocket,
    #[error("Server failed to parse data!")]
    ServerIncomingDataParseFailure,
    #[error("Server worker failed to start: {0}")]
    FailedToStartWorker(#[from] FeagiWorkerSpawnError),
    #[error("Server worker failed to acknowledge stopping: {0}")]
    FailedToStopWorker(#[from] FeagiRequestResponseError),
    #[error("Server worker panicked!")]
    WorkerPanicked,
}
