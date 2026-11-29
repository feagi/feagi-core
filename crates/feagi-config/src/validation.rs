// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Configuration validation
//!
//! This module provides validation logic to ensure configuration values are
//! consistent, within valid ranges, and don't conflict with each other.

use crate::{ConfigError, ConfigResult, FeagiConfig};

/// Validation errors that can occur during config validation
#[derive(Debug, Clone)]
pub enum ConfigValidationError {
    InvalidPortRange {
        port_name: String,
        port: u16,
    },
    PortConflict {
        port1: String,
        port2: String,
        port: u16,
    },
    MissingRequired {
        field: String,
    },
    InvalidValue {
        field: String,
        reason: String,
    },
}

impl std::fmt::Display for ConfigValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPortRange { port_name, port } => {
                write!(
                    f,
                    "Port {} = {} is outside valid range (1024-65535)",
                    port_name, port
                )
            }
            Self::PortConflict { port1, port2, port } => {
                write!(
                    f,
                    "Port conflict: {} and {} both use port {}",
                    port1, port2, port
                )
            }
            Self::MissingRequired { field } => {
                write!(f, "Missing required configuration: {}", field)
            }
            Self::InvalidValue { field, reason } => {
                write!(f, "Invalid configuration value for {}: {}", field, reason)
            }
        }
    }
}

/// Validate the complete configuration
///
/// Checks for:
/// - Port ranges (1024-65535 for non-root ports)
/// - Port conflicts (no two services using the same port)
/// - Required fields
/// - Valid value ranges
///
/// # Errors
///
/// Returns `ConfigError::ValidationError` with details if validation fails
pub fn validate_config(config: &FeagiConfig) -> ConfigResult<()> {
    let mut errors = Vec::new();

    // Validate port ranges
    validate_port_ranges(config, &mut errors);

    // Validate port conflicts
    validate_port_conflicts(config, &mut errors);

    // Validate required fields
    validate_required_fields(config, &mut errors);

    // Validate value ranges
    validate_value_ranges(config, &mut errors);

    // If any errors, return them
    if !errors.is_empty() {
        let error_messages = errors
            .iter()
            .map(|e| format!("  - {}", e))
            .collect::<Vec<_>>()
            .join("\n");

        return Err(ConfigError::ValidationError(format!(
            "Configuration validation failed:\n{}",
            error_messages
        )));
    }

    Ok(())
}

/// Validate that all ports are within valid range (1024-65535)
fn validate_port_ranges(config: &FeagiConfig, errors: &mut Vec<ConfigValidationError>) {
    // API port
    if config.api.port < 1024 {
        errors.push(ConfigValidationError::InvalidPortRange {
            port_name: "api.port".to_string(),
            port: config.api.port,
        });
    }

    // Agent ports
    if config.agent.registration_port < 1024 {
        errors.push(ConfigValidationError::InvalidPortRange {
            port_name: "agent.registration_port".to_string(),
            port: config.agent.registration_port,
        });
    }
    if config.agent.sensory_port < 1024 {
        errors.push(ConfigValidationError::InvalidPortRange {
            port_name: "agent.sensory_port".to_string(),
            port: config.agent.sensory_port,
        });
    }
    if config.agent.motor_port < 1024 {
        errors.push(ConfigValidationError::InvalidPortRange {
            port_name: "agent.motor_port".to_string(),
            port: config.agent.motor_port,
        });
    }

    // ZMQ ports
    for (port_name, port) in config.ports.all_ports() {
        if port < 1024 {
            errors.push(ConfigValidationError::InvalidPortRange {
                port_name: format!("ports.{}", port_name),
                port,
            });
        }
    }
}

/// Validate that no two services use the same port
fn validate_port_conflicts(config: &FeagiConfig, errors: &mut Vec<ConfigValidationError>) {
    let mut port_map: std::collections::HashMap<u16, Vec<String>> =
        std::collections::HashMap::new();

    // Collect ports that MUST be unique
    port_map
        .entry(config.api.port)
        .or_default()
        .push("api.port".to_string());

    // Note: agent.*_port and ports.zmq_*_port may legitimately use the same values
    // as they refer to the same underlying ZMQ endpoints from different perspectives.
    // We only check for conflicts within each namespace.

    // Collect all ZMQ ports (these must be unique within the ports namespace)
    let zmq_ports = config.ports.all_ports();
    let mut zmq_port_set: std::collections::HashMap<u16, Vec<String>> =
        std::collections::HashMap::new();

    for (port_name, port) in zmq_ports {
        zmq_port_set
            .entry(port)
            .or_default()
            .push(format!("ports.{}", port_name));
    }

    // Check for conflicts within ZMQ ports
    for (port, services) in zmq_port_set.iter() {
        if services.len() > 1 {
            for i in 0..services.len() - 1 {
                for j in i + 1..services.len() {
                    errors.push(ConfigValidationError::PortConflict {
                        port1: services[i].clone(),
                        port2: services[j].clone(),
                        port: *port,
                    });
                }
            }
        }
    }

    // Check if API port conflicts with any ZMQ port
    if zmq_port_set.contains_key(&config.api.port) {
        for zmq_service in &zmq_port_set[&config.api.port] {
            errors.push(ConfigValidationError::PortConflict {
                port1: "api.port".to_string(),
                port2: zmq_service.clone(),
                port: config.api.port,
            });
        }
    }
}

/// Validate required fields are not empty
fn validate_required_fields(config: &FeagiConfig, errors: &mut Vec<ConfigValidationError>) {
    // API hosts required
    if config.api.bind_host.is_empty() {
        errors.push(ConfigValidationError::MissingRequired {
            field: "api.bind_host".to_string(),
        });
    }
    if config.api.advertised_host.is_empty() {
        errors.push(ConfigValidationError::MissingRequired {
            field: "api.advertised_host".to_string(),
        });
    }

    // ZMQ hosts required
    if config.zmq.bind_host.is_empty() {
        errors.push(ConfigValidationError::MissingRequired {
            field: "zmq.bind_host".to_string(),
        });
    }
    if config.zmq.advertised_host.is_empty() {
        errors.push(ConfigValidationError::MissingRequired {
            field: "zmq.advertised_host".to_string(),
        });
    }

    // Agent default host required
    if config.agents.default_host.is_empty() {
        errors.push(ConfigValidationError::MissingRequired {
            field: "agents.default_host".to_string(),
        });
    }
}

/// Validate value ranges and constraints
fn validate_value_ranges(config: &FeagiConfig, errors: &mut Vec<ConfigValidationError>) {
    // GPU memory fraction must be between 0.0 and 1.0
    if config.resources.gpu_memory_fraction < 0.0 || config.resources.gpu_memory_fraction > 1.0 {
        errors.push(ConfigValidationError::InvalidValue {
            field: "resources.gpu_memory_fraction".to_string(),
            reason: "must be between 0.0 and 1.0".to_string(),
        });
    }

    // Timeouts must be positive
    if config.timeouts.graceful_shutdown <= 0.0 {
        errors.push(ConfigValidationError::InvalidValue {
            field: "timeouts.graceful_shutdown".to_string(),
            reason: "must be positive".to_string(),
        });
    }

    // Burst engine timestep must be positive
    if config.neural.burst_engine_timestep <= 0.0 {
        errors.push(ConfigValidationError::InvalidValue {
            field: "neural.burst_engine_timestep".to_string(),
            reason: "must be positive".to_string(),
        });
    }

    // Agent polling period must be a positive, finite number of milliseconds
    if !config.agent.polling_interval_ms.is_finite() || config.agent.polling_interval_ms <= 0.0 {
        errors.push(ConfigValidationError::InvalidValue {
            field: "agent.polling_interval_ms".to_string(),
            reason: "must be a positive number of milliseconds".to_string(),
        });
    }

    // Ordered audio ingest needs room for at least one frame per stream
    if config.burst_engine.sequential_ingest_max_frames == 0 {
        errors.push(ConfigValidationError::InvalidValue {
            field: "burst_engine.sequential_ingest_max_frames".to_string(),
            reason: "must be at least 1".to_string(),
        });
    }

    // Stimulus schedule caps must allow at least one schedule of at least one voxel
    if config.burst_engine.stimulus_schedule_max_schedules == 0 {
        errors.push(ConfigValidationError::InvalidValue {
            field: "burst_engine.stimulus_schedule_max_schedules".to_string(),
            reason: "must be at least 1".to_string(),
        });
    }
    if config
        .burst_engine
        .stimulus_schedule_max_voxels_per_schedule
        == 0
    {
        errors.push(ConfigValidationError::InvalidValue {
            field: "burst_engine.stimulus_schedule_max_voxels_per_schedule".to_string(),
            reason: "must be at least 1".to_string(),
        });
    }

    // Burst engine mode must be "inference" or "design"
    if config.burst_engine.mode != "inference" && config.burst_engine.mode != "design" {
        errors.push(ConfigValidationError::InvalidValue {
            field: "burst_engine.mode".to_string(),
            reason: "must be 'inference' or 'design'".to_string(),
        });
    }

    // Visualization transport policy must be a known value.
    // This is enforced here (in addition to serde defaults) so invalid TOML fails fast.
    match config.visualization.transport.as_str() {
        "auto" | "websocket" | "shm" => {}
        other => {
            errors.push(ConfigValidationError::InvalidValue {
                field: "visualization.transport".to_string(),
                reason: format!("must be 'auto', 'websocket', or 'shm' (got '{}')", other),
            });
        }
    }

    // Advertised hosts must be routable; wildcard bind addresses are not valid for discovery.
    validate_advertised_host("api.advertised_host", &config.api.advertised_host, errors);
    validate_advertised_host("zmq.advertised_host", &config.zmq.advertised_host, errors);
    validate_advertised_host(
        "websocket.advertised_host",
        &config.websocket.advertised_host,
        errors,
    );
    validate_advertised_host(
        "agent.advertised_host",
        &config.agent.advertised_host,
        errors,
    );
}

fn validate_advertised_host(field: &str, host: &str, errors: &mut Vec<ConfigValidationError>) {
    let trimmed = host.trim();
    let is_non_routable = matches!(trimmed, "0.0.0.0" | "::" | "[::]" | "*");
    if is_non_routable {
        errors.push(ConfigValidationError::InvalidValue {
            field: field.to_string(),
            reason: "must be routable; wildcard bind addresses are not allowed".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FeagiConfig;

    #[test]
    fn test_default_config_is_valid() {
        let config = FeagiConfig::default();
        let result = validate_config(&config);
        if let Err(e) = &result {
            eprintln!("Validation error: {}", e);
        }
        assert!(result.is_ok());
    }

    #[test]
    fn test_invalid_port_range() {
        let mut config = FeagiConfig::default();
        config.api.port = 80; // Too low (< 1024)

        let result = validate_config(&config);
        assert!(result.is_err());

        if let Err(ConfigError::ValidationError(msg)) = result {
            assert!(msg.contains("api.port"));
            assert!(msg.contains("1024-65535"));
        }
    }

    #[test]
    fn test_port_conflict() {
        let mut config = FeagiConfig::default();
        config.api.port = 5555;
        config.agent.sensory_port = 5555; // Conflict!

        let result = validate_config(&config);
        assert!(result.is_err());

        if let Err(ConfigError::ValidationError(msg)) = result {
            assert!(msg.contains("Port conflict"));
            assert!(msg.contains("5555"));
        }
    }

    #[test]
    fn test_missing_required_field() {
        let mut config = FeagiConfig::default();
        config.api.bind_host = String::new(); // Empty bind_host

        let result = validate_config(&config);
        assert!(result.is_err());

        if let Err(ConfigError::ValidationError(msg)) = result {
            assert!(msg.contains("api.bind_host"));
        }
    }

    #[test]
    fn test_invalid_gpu_memory_fraction() {
        let mut config = FeagiConfig::default();
        config.resources.gpu_memory_fraction = 1.5; // > 1.0

        let result = validate_config(&config);
        assert!(result.is_err());

        if let Err(ConfigError::ValidationError(msg)) = result {
            assert!(msg.contains("gpu_memory_fraction"));
            assert!(msg.contains("0.0 and 1.0"));
        }
    }

    #[test]
    fn test_agent_polling_interval_must_be_positive_and_finite() {
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut config = FeagiConfig::default();
            config.agent.polling_interval_ms = bad;
            match validate_config(&config) {
                Err(ConfigError::ValidationError(msg)) => {
                    assert!(msg.contains("agent.polling_interval_ms"), "{bad}: {msg}")
                }
                other => panic!("{bad} should be rejected, got {other:?}"),
            }
        }
    }

    #[test]
    fn test_sequential_ingest_depth_must_be_at_least_one() {
        let mut config = FeagiConfig::default();
        config.burst_engine.sequential_ingest_max_frames = 0;
        match validate_config(&config) {
            Err(ConfigError::ValidationError(msg)) => {
                assert!(msg.contains("burst_engine.sequential_ingest_max_frames"))
            }
            other => panic!("0 should be rejected, got {other:?}"),
        }
    }

    #[test]
    fn test_stimulus_schedule_caps_must_be_at_least_one() {
        let mut config = FeagiConfig::default();
        config.burst_engine.stimulus_schedule_max_schedules = 0;
        match validate_config(&config) {
            Err(ConfigError::ValidationError(msg)) => {
                assert!(msg.contains("burst_engine.stimulus_schedule_max_schedules"))
            }
            other => panic!("0 should be rejected, got {other:?}"),
        }
        let mut config = FeagiConfig::default();
        config
            .burst_engine
            .stimulus_schedule_max_voxels_per_schedule = 0;
        match validate_config(&config) {
            Err(ConfigError::ValidationError(msg)) => {
                assert!(msg.contains("burst_engine.stimulus_schedule_max_voxels_per_schedule"))
            }
            other => panic!("0 should be rejected, got {other:?}"),
        }
        assert!(validate_config(&FeagiConfig::default()).is_ok());
    }

    #[test]
    fn test_invalid_burst_engine_mode() {
        let mut config = FeagiConfig::default();
        config.burst_engine.mode = "invalid_mode".to_string();

        let result = validate_config(&config);
        assert!(result.is_err());

        if let Err(ConfigError::ValidationError(msg)) = result {
            assert!(msg.contains("burst_engine.mode"));
            assert!(msg.contains("inference"));
            assert!(msg.contains("design"));
        }
    }

    #[test]
    fn test_non_routable_advertised_host_is_rejected() {
        let mut config = FeagiConfig::default();
        config.websocket.advertised_host = "0.0.0.0".to_string();

        let result = validate_config(&config);
        assert!(result.is_err());

        if let Err(ConfigError::ValidationError(msg)) = result {
            assert!(msg.contains("websocket.advertised_host"));
            assert!(msg.contains("routable"));
        }
    }
}
