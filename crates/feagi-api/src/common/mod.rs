// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

// Common types used across all transports

pub mod agent_registration;
pub mod device_registration_store;
pub mod error;
pub mod genome_transition;
pub mod request;
pub mod response;
pub mod types;
pub(crate) mod unit_placement;
pub use types::{ApiState, Json, Path, Query, State};

pub use error::{ApiError, ApiErrorCode};
pub use request::ApiRequest;
pub use response::{ApiResponse, EmptyResponse};

/// Result type for API operations
pub type ApiResult<T> = Result<T, ApiError>;
