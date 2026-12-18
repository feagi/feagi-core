// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Core types and error handling for FEAGI Evolution.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use thiserror::Error;

/// Result type for evolution operations
pub type EvoResult<T> = Result<T, EvoError>;

/// Error types for evolution operations
#[derive(Error, Debug)]
pub enum EvoError {
    #[error("Invalid genome: {0}")]
    InvalidGenome(String),

    /// The genome names a feature (for example a modulator type) this build does not read.
    /// Distinct from `InvalidGenome`: a newer build may read it, so upgrading is the remedy.
    #[error("Invalid genome: {context}: {feature}")]
    UnknownFeature {
        /// Where in the genome it was found (for example `modulator 'm1'`).
        context: String,
        /// The unknown feature.
        feature: feagi_structures::genomic::UnknownFeature,
    },

    #[error("Genome validation failed: {0}")]
    ValidationFailed(String),

    #[error("JSON parsing error: {0}")]
    JsonError(String),

    #[error("I/O error: {0}")]
    IoError(String),

    #[error("Internal error: {0}")]
    Internal(String),

    #[error("Invalid cortical area: {0}")]
    InvalidArea(String),

    #[error("Invalid brain region: {0}")]
    InvalidRegion(String),
}

// Convert from serde_json::Error
impl From<serde_json::Error> for EvoError {
    fn from(err: serde_json::Error) -> Self {
        EvoError::JsonError(err.to_string())
    }
}

// Convert from std::io::Error
impl From<std::io::Error> for EvoError {
    fn from(err: std::io::Error) -> Self {
        EvoError::IoError(err.to_string())
    }
}

// Convert from FeagiDataError
impl From<feagi_structures::FeagiDataError> for EvoError {
    fn from(err: feagi_structures::FeagiDataError) -> Self {
        match &err {
            feagi_structures::FeagiDataError::BadParameters(msg) => {
                EvoError::InvalidArea(msg.clone())
            }
            _ => EvoError::Internal(err.to_string()),
        }
    }
}
