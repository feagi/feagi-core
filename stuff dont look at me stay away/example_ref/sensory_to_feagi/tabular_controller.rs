// Copyright 2025 Neuraville Inc.
// All Rights Reserved - Proprietary
//
//! SDK-based tabular controller for feagi-desktop
//!
//! This controller sends tabular rows to FEAGI's Miscellaneous IPU cortical area
//! using XYZP encoding with Z depth representing values.

use anyhow::{Context, Result};
use feagi_agent::clients::async_helpers::tokio_generic_implementations::{
    TokioDriverConfig, TokioEmbodimentAgent,
};
use feagi_agent::clients::SessionTimingConfig;
use feagi_agent::{AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::FeagiZmqClientRequesterProperties;
use feagi_sensorimotor::data_types::{descriptors::MiscDataDimensions, MiscData};
use feagi_sensorimotor::wrapped_io_data::WrappedIOData;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalChannelCount, CorticalChannelIndex, CorticalUnitIndex,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling;
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::SensoryCorticalUnit;

const AUTH_TOKEN_LENGTH: usize = 32;
use crate::controllers::log_manager;
use crate::plugins::session_recovery::{recovery_for, AgentRecoveryBoxed};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Tabular encoder configuration
#[derive(Debug, Clone)]
pub struct TabularEncoderConfig {
    // Identity
    pub agent_id: String,
    pub agent_descriptor_manufacturer: String,
    pub agent_descriptor_name: String,
    pub agent_descriptor_version: u32,
    pub cortical_unit_id: u8, // Cortical unit index (which unit of this type)

    // FEAGI network configuration
    pub feagi_host: String,
    pub feagi_api_port: u16,
    pub feagi_zmq_registration_port: u16,
    pub feagi_zmq_sensory_port: u16,
    pub feagi_tick_hz: u32,
    pub feagi_heartbeat_interval_s: f64,
    pub feagi_connection_timeout_ms: u64,
    pub feagi_registration_retries: u32,

    // Tabular-specific configuration
    pub channel_count: u32, // Number of columns (channels)
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

impl TabularEncoderConfig {
    /// Get cortical ID for tabular input (misc IPU).
    pub fn cortical_id(&self) -> CorticalID {
        SensoryCorticalUnit::get_cortical_ids_array_for_misc_data_with_parameters(
            FrameChangeHandling::Absolute,
            CorticalUnitIndex::from(u16::from(self.cortical_unit_id)),
        )[0]
    }

    /// Get ZMQ registration endpoint
    pub fn registration_endpoint(&self) -> String {
        format!(
            "tcp://{}:{}",
            self.feagi_host, self.feagi_zmq_registration_port
        )
    }

    /// Validate configuration.
    pub fn validate(&self) -> Result<()> {
        if self.agent_id.is_empty() {
            return Err(anyhow::anyhow!("agent_id cannot be empty"));
        }

        if self.feagi_tick_hz == 0 {
            return Err(anyhow::anyhow!("feagi_tick_hz must be > 0"));
        }

        if self.channel_count == 0 {
            return Err(anyhow::anyhow!("channel_count must be > 0"));
        }

        if self.width == 0 || self.height == 0 || self.depth == 0 {
            return Err(anyhow::anyhow!("width, height, and depth must be > 0"));
        }

        Ok(())
    }
}

/// Tabular controller for sending row data to FEAGI.
pub struct TabularController {
    embodiment: TokioEmbodimentAgent,
    config: TabularEncoderConfig,
    registration_endpoint: String,
    cortical_id: CorticalID,
    cortical_unit_id: CorticalUnitIndex,
    channel_count: usize,
    width: u32,
    height: u32,
    depth: u32,
    running: Arc<AtomicBool>,
    log_file: Arc<Mutex<PathBuf>>,
    /// FEAGI ended the session or restarted: the shared supervisor registers again (see `session_recovery`).
    recovery: AgentRecoveryBoxed,
}

impl TabularController {
    fn create_connected_embodiment(
        config: &TabularEncoderConfig,
        cortical_unit_id: CorticalUnitIndex,
    ) -> Result<TokioEmbodimentAgent> {
        let agent_descriptor = AgentDescriptor::new(
            &config.agent_descriptor_manufacturer,
            &config.agent_descriptor_name,
            config.agent_descriptor_version,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("Invalid AgentDescriptor configuration")?;

        let registration_endpoint = config.registration_endpoint();
        let registration_properties = Box::new(
            FeagiZmqClientRequesterProperties::new(&registration_endpoint)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to create ZMQ registration endpoint")?,
        );
        let auth_token = AuthToken::new([0u8; AUTH_TOKEN_LENGTH]);

        let heartbeat_interval_ms =
            u64::try_from(Duration::from_secs_f64(config.feagi_heartbeat_interval_s).as_millis())
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Heartbeat interval out of range")?;

        let tick_period = Duration::from_secs_f64(1.0 / config.feagi_tick_hz as f64);
        let driver = TokioDriverConfig {
            poll_interval: tick_period,
            timing: SessionTimingConfig {
                heartbeat_interval_ms,
                registration_deadline_ms: Some(config.feagi_connection_timeout_ms),
            },
            sensory_rate_negotiation: None,
        };

        let mut embodiment = TokioEmbodimentAgent::new_unconnected(
            registration_properties,
            agent_descriptor,
            auth_token,
            vec![
                feagi_agent::AgentCapabilities::SendSensorData,
                feagi_agent::AgentCapabilities::ReceiveMotorData,
            ],
            driver,
        );

        {
            let mut sensor_cache = embodiment.get_embodiment_mut().get_sensor_cache();
            let misc_data_dimensions =
                MiscDataDimensions::new(config.width, config.height, config.depth)
                    .context("Failed to create MiscData dimensions")?;
            let channel_count = CorticalChannelCount::new(config.channel_count)
                .context("Failed to create channel count")?;

            sensor_cache
                .misc_data_register(
                    cortical_unit_id,
                    channel_count,
                    FrameChangeHandling::Absolute,
                    misc_data_dimensions,
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to register misc/tabular sensor")?;
        }

        embodiment
            .connect_and_register_spin()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to connect to FEAGI")?;

        Ok(embodiment)
    }

    /// One supervised tick: re-registers when FEAGI ended the session, as the shared policy allows.
    fn recover(&mut self) {
        let before = self.recovery.rebuilds;
        self.recovery.tick(&mut self.embodiment);
        if self.recovery.rebuilds != before {
            if let Ok(log_path) = self.log_file.lock() {
                let _ = log_manager::append_plugin_log(
                    &*log_path,
                    Some("TABULAR"),
                    &format!(
                        "Tabular controller registered again (endpoint={})",
                        self.registration_endpoint
                    ),
                );
            }
        }
    }

    /// Create a new tabular controller and register the misc sensor.
    pub async fn new(config: TabularEncoderConfig, log_file: PathBuf) -> Result<Self> {
        config.validate().context("Invalid tabular configuration")?;

        let registration_endpoint = config.registration_endpoint();
        let cortical_unit_id = CorticalUnitIndex::from(u16::from(config.cortical_unit_id));
        let embodiment = Self::create_connected_embodiment(&config, cortical_unit_id)?;

        {
            let mut file = log_manager::open_plugin_log(&log_file, true)
                .context("Failed to open tabular log file")?;
            log_manager::write_plugin_log_line(
                &mut file,
                Some("TABULAR"),
                &format!(
                    "Tabular controller registered (channels={}, dims={}x{}x{})",
                    config.channel_count, config.width, config.height, config.depth
                ),
            )
            .context("Failed to write tabular log")?;
        }

        let channel_count_usize = config.channel_count as usize;
        let recovery = {
            let connect_config = config.clone();
            recovery_for(
                "sensory-generator",
                config.feagi_connection_timeout_ms,
                // This app creates no area of its own (FEAGI does, from the registration): its start path is the registration.
                || Ok(()),
                move || {
                    Self::create_connected_embodiment(&connect_config, cortical_unit_id)
                        .map_err(|e| format!("{e:#}"))
                },
            )
        };
        let cortical_id = config.cortical_id();
        let channel_count_cached = channel_count_usize;
        let width = config.width;
        let height = config.height;
        let depth = config.depth;

        Ok(Self {
            embodiment,
            config,
            registration_endpoint,
            cortical_id,
            cortical_unit_id,
            channel_count: channel_count_cached,
            width,
            height,
            depth,
            running: Arc::new(AtomicBool::new(true)),
            log_file: Arc::new(Mutex::new(log_file)),
            recovery,
        })
    }

    /// Send a single row encoded as Z-depth values.
    ///
    /// Note: With the new API, we write to cache and send. For multi-channel tabular data,
    /// this sends all channels together via the embodiment agent's sensor cache.
    pub fn send_row(&mut self, z_values: Vec<u32>) -> Result<()> {
        if !self.running.load(Ordering::SeqCst) {
            return Err(anyhow::anyhow!("Tabular controller is not running"));
        }

        if z_values.len() != self.channel_count {
            return Err(anyhow::anyhow!(
                "Tabular row length mismatch: expected {}, got {}",
                self.channel_count,
                z_values.len()
            ));
        }

        // FEAGI ended this session (a genome load, a restart): nothing is sent until the shared
        // supervisor has registered again.
        if !self.embodiment.is_registered() {
            self.recover();
            if !self.recovery.is_registered() {
                return Ok(());
            }
        }

        let dimensions = MiscDataDimensions::new(self.width, self.height, self.depth)
            .context("Failed to create tabular misc-data dimensions")?;
        let mut misc_data = MiscData::new(&dimensions)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to allocate tabular misc-data frame")?;

        {
            let frame = misc_data.get_internal_data_mut();
            let max_z = self.depth.saturating_sub(1) as usize;
            for (x_idx, z_val) in z_values.iter().enumerate() {
                let clamped_z = (*z_val as usize).min(max_z);
                frame[(x_idx, 0, clamped_z)] = 1.0;
            }
        }

        {
            let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
            sensor_cache
                .misc_data_write(
                    self.cortical_unit_id,
                    CorticalChannelIndex::from(0u32),
                    WrappedIOData::MiscData(misc_data),
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to write tabular row to sensor cache")?;
        }

        let send_result = self
            .embodiment
            .send_encoded_sensor_data()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to send tabular row to FEAGI");
        if let Err(send_error) = send_result {
            let rebuilds = self.recovery.rebuilds;
            self.recover();
            if self.recovery.is_registered() && self.recovery.rebuilds == rebuilds {
                // FEAGI still knows the session: a plain send failure.
                return Err(send_error);
            }
            // The session ended: this row is dropped; rows go out again once registered.
        }

        Ok(())
    }

    /// Check if the controller is still running.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Stop the controller and disconnect from FEAGI.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // A stop cancels recovery and never triggers it.
        self.recovery.stop();
        let _ = self.embodiment.request_deregistration_and_disconnect(
            Some("tabular controller stop requested".to_string()),
            Some(self.config.feagi_connection_timeout_ms),
        );

        if let Ok(log_path) = self.log_file.lock() {
            let _ = log_manager::append_plugin_log(
                &*log_path,
                Some("TABULAR"),
                "Tabular controller stopped",
            );
        }
    }
}

/// Create tabular encoder config from desktop settings.
pub fn build_tabular_config(
    agent_id: String,
    cortical_unit_id: u8, // Cortical unit index (which unit of this type)
    channel_count: u32,
    width: u32,
    height: u32,
    depth: u32,
    net_cfg: &crate::feagi_network_config::FeagiNetworkConfig,
) -> TabularEncoderConfig {
    TabularEncoderConfig {
        agent_id,
        agent_descriptor_manufacturer: net_cfg.agent_descriptor_manufacturer.clone(),
        agent_descriptor_name: net_cfg.tabular_controller_agent_name.clone(),
        agent_descriptor_version: net_cfg.agent_descriptor_version,
        cortical_unit_id,
        feagi_host: net_cfg.feagi_api_host.clone(),
        feagi_api_port: net_cfg.feagi_api_port,
        feagi_zmq_registration_port: net_cfg.feagi_zmq_registration_port,
        feagi_zmq_sensory_port: net_cfg.feagi_zmq_sensory_port,
        feagi_tick_hz: net_cfg.feagi_tick_hz,
        feagi_heartbeat_interval_s: net_cfg.feagi_heartbeat_interval_s,
        feagi_connection_timeout_ms: net_cfg.feagi_connection_timeout_ms,
        feagi_registration_retries: net_cfg.feagi_registration_retries,
        channel_count,
        width,
        height,
        depth,
    }
}
