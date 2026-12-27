#[cfg(feature = "rest_server")]
use crate::feagi_interop::transport::rest::server::error::FeagiRestServerError;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum FeagiInteropError {
    #[error("Failed to find to socket")]
    FailedToBindSocket,
    #[cfg(feature = "rest_server")]
    #[error(transparent)]
    RestServerError(#[from] FeagiRestServerError),
}
