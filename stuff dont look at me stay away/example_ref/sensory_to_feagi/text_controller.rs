// Copyright 2025 Neuraville Inc.
// All Rights Reserved - Proprietary

//! SDK-based text controller for feagi-desktop using sensor cache

use anyhow::{Context, Result};
use feagi_agent::clients::async_helpers::tokio_generic_implementations::{
    TokioDriverConfig, TokioEmbodimentAgent,
};
use feagi_agent::clients::SessionTimingConfig;
use feagi_agent::{AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::FeagiZmqClientRequesterProperties;
use feagi_sensorimotor::data_types::descriptors::MiscDataDimensions;
use feagi_sensorimotor::data_types::encode_token_id_to_misc_data;
use feagi_sensorimotor::wrapped_io_data::WrappedIOData;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalChannelCount, CorticalChannelIndex, CorticalSubUnitIndex, CorticalUnitIndex,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, IOCorticalAreaConfigurationFlag,
};
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::SensoryCorticalUnit;

const AUTH_TOKEN_LENGTH: usize = 32;
use crate::controllers::log_manager;
use crate::plugins::session_recovery::{block_on_thread, recovery_for, AgentRecoveryBoxed};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Text encoder configuration
#[derive(Debug, Clone)]
pub struct TextEncoderConfig {
    pub agent_id: String,
    pub agent_descriptor_manufacturer: String,
    pub agent_descriptor_name: String,
    pub agent_descriptor_version: u32,
    pub cortical_unit_id: u8,
    pub feagi_host: String,
    pub feagi_api_port: u16,
    pub feagi_zmq_registration_port: u16,
    pub feagi_zmq_sensory_port: u16,
    pub feagi_tick_hz: u32,
    pub feagi_heartbeat_interval_s: f64,
    pub feagi_connection_timeout_ms: u64,
    pub feagi_registration_retries: u32,
}

/// Cortical ID for text IPU (`iten`), matching `text_english_input_register` / encoder.
fn text_english_input_cortical_id(cortical_unit_id: u8, frame: FrameChangeHandling) -> CorticalID {
    SensoryCorticalUnit::get_cortical_ids_array_for_text_english_input_with_parameters(
        frame,
        CorticalUnitIndex::from(u16::from(cortical_unit_id)),
    )[0]
}

/// Same gap as count IPU: device registration does not auto-create this area until genome reload.
async fn ensure_text_english_input_cortical_area_via_api(
    config: &TextEncoderConfig,
    frame_change_handling: FrameChangeHandling,
    log_file: &PathBuf,
) -> Result<()> {
    let expected_b64 =
        text_english_input_cortical_id(config.cortical_unit_id, frame_change_handling).as_base_64();

    let already_present = match text_area_present_on_connectome(config, &expected_b64).await {
        Ok(p) => p,
        Err(e) => {
            let _ = log_manager::append_plugin_log(
                log_file,
                Some("TEXT"),
                &format!(
                    "Text IPU connectome probe failed; not creating IPU (expected_id={expected_b64}): {e}"
                ),
            );
            return Err(super::map_connectome_probe_failure(
                "text",
                &expected_b64,
                e,
            ));
        }
    };

    if already_present {
        let _ = log_manager::append_plugin_log(
            log_file,
            Some("TEXT"),
            &format!("Text English IPU already present (cortical_id={expected_b64})"),
        );
        return Ok(());
    }

    let unit = SensoryCorticalUnit::TextEnglishInput;
    let id_ref = unit.get_cortical_id_unit_reference();
    let unit_key = format!("i{}", std::str::from_utf8(&id_ref).unwrap_or(""));
    let device_count = 1usize;

    let data_type_config = IOCorticalAreaConfigurationFlag::Misc(frame_change_handling)
        .to_data_type_configuration_flag();

    let url = format!(
        "http://{}:{}/v1/cortical_area/cortical_area",
        config.feagi_host, config.feagi_api_port
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(config.feagi_connection_timeout_ms))
        .build()
        .context("Failed to build text controller HTTP client")?;

    let payload = serde_json::json!({
        "cortical_id": unit_key,
        "cortical_type": "IPU",
        "group_id": config.cortical_unit_id,
        "device_count": device_count,
        "coordinates_3d": [0, 0, 0],
        "data_type_configs_by_subunit": {
            "0": data_type_config
        }
    });

    let resp = client
        .post(url)
        .json(&payload)
        .send()
        .await
        .context("Failed to request text IPU cortical area creation")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let _ = log_manager::append_plugin_log(
            log_file,
            Some("TEXT"),
            &format!(
                "FEAGI text English IPU create failed: http {status}: {body} (expected_id={expected_b64})"
            ),
        );
        return Err(anyhow::anyhow!(
            "FEAGI cortical area create failed: http {status}: {body}"
        ));
    }

    let _ = log_manager::append_plugin_log(
        log_file,
        Some("TEXT"),
        &format!(
            "Ensured text English IPU via API (cortical_type_key={unit_key}, group_id={}, data_type_u16={}, expected_id={expected_b64})",
            config.cortical_unit_id, data_type_config
        ),
    );

    Ok(())
}

async fn text_area_present_on_connectome(
    config: &TextEncoderConfig,
    expected_b64: &str,
) -> Result<bool> {
    super::cortical_area_id_present(
        &config.feagi_host,
        config.feagi_api_port,
        config.feagi_connection_timeout_ms,
        expected_b64,
    )
    .await
}

/// Text controller using EmbodimentAgent for proper burst-aligned processing
pub struct TextController {
    embodiment: Arc<Mutex<TokioEmbodimentAgent>>,
    config: TextEncoderConfig,
    registration_endpoint: String,
    token_queue: Arc<Mutex<VecDeque<(u32, String)>>>, // (token_id, original_text) pairs
    running: Arc<AtomicBool>,
    tick_period: Duration,
    cortical_unit_id: CorticalUnitIndex,
    channel_index: CorticalChannelIndex,
    token_depth: u32,
    log_file: PathBuf,
    /// FEAGI ended the session or restarted: the shared supervisor registers again (see `session_recovery`).
    recovery: AgentRecoveryBoxed,
    token_count: Arc<Mutex<u64>>, // Track tokens sent for logging
}

impl TextController {
    /// One supervised tick on the session: upkeep while registered, a rebuild (the area is
    /// ensured again, then the agent registers) when FEAGI ended it, as the shared policy allows.
    fn recover(&mut self, reason: &str) {
        let before = self.recovery.rebuilds;
        let state = {
            let mut embodiment = self.embodiment.lock().unwrap();
            self.recovery.tick(&mut embodiment)
        };
        if self.recovery.rebuilds != before {
            let _ = log_manager::append_plugin_log(
                &self.log_file,
                Some("RECONNECT"),
                &format!(
                    "Registered again with FEAGI (reason={reason}, endpoint={})",
                    self.registration_endpoint
                ),
            );
        } else if !self.recovery.is_registered() {
            let _ = log_manager::append_plugin_log(
                &self.log_file,
                Some("RECONNECT-WAIT"),
                &format!("state={state:?}, reason={reason}"),
            );
        }
    }

    fn maintain_liveness(&mut self) -> Result<()> {
        self.recover("liveness tick");
        Ok(())
    }

    fn create_connected_embodiment(
        config: &TextEncoderConfig,
        cortical_unit_id: CorticalUnitIndex,
        token_depth: u32,
    ) -> Result<TokioEmbodimentAgent> {
        let agent_descriptor = AgentDescriptor::new(
            &config.agent_descriptor_manufacturer,
            &config.agent_descriptor_name,
            config.agent_descriptor_version,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("Invalid AgentDescriptor configuration")?;

        let registration_endpoint = format!(
            "tcp://{}:{}",
            config.feagi_host, config.feagi_zmq_registration_port
        );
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
            let misc_data_dimensions = MiscDataDimensions::new(1, 1, token_depth)
                .context("Failed to create MiscData dimensions")?;

            let channel_count =
                CorticalChannelCount::new(1).context("Failed to create channel count")?;

            sensor_cache
                .text_english_input_register(
                    cortical_unit_id,
                    channel_count,
                    FrameChangeHandling::Absolute,
                    misc_data_dimensions,
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to register text sensor")?;
        }

        embodiment
            .connect_and_register_spin()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to connect to FEAGI")?;
        Ok(embodiment)
    }

    /// Create a new text controller using EmbodimentAgent
    pub async fn new(config: TextEncoderConfig, log_file: PathBuf) -> Result<Self> {
        let tick_period = Duration::from_secs_f64(1.0 / config.feagi_tick_hz as f64);

        // Get cortical unit ID and topology depth
        let cortical_unit_id = CorticalUnitIndex::from(u16::from(config.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);

        // Use canonical template defaults to derive token depth (1x1x16)
        let topology_map = SensoryCorticalUnit::TextEnglishInput.get_unit_default_topology();
        let default_topology = topology_map
            .get(&CorticalSubUnitIndex::from(0u8))
            .context("Missing default topology for text input")?;
        let token_depth = default_topology.channel_dimensions_default[2];

        let registration_endpoint = format!(
            "tcp://{}:{}",
            config.feagi_host, config.feagi_zmq_registration_port
        );

        ensure_text_english_input_cortical_area_via_api(
            &config,
            FrameChangeHandling::Absolute,
            &log_file,
        )
        .await
        .context("Failed to ensure text English IPU exists on FEAGI connectome")?;

        let embodiment = Self::create_connected_embodiment(&config, cortical_unit_id, token_depth)?;
        let recovery = {
            let (replan_config, replan_log) = (config.clone(), log_file.clone());
            let connect_config = config.clone();
            recovery_for(
                "sensory-generator",
                config.feagi_connection_timeout_ms,
                // The start path again: the area a genome load removed is created before registering.
                move || {
                    block_on_thread(ensure_text_english_input_cortical_area_via_api(
                        &replan_config,
                        FrameChangeHandling::Absolute,
                        &replan_log,
                    ))
                    .map(|_| ())
                    .map_err(|e| format!("{e:#}"))
                },
                move || {
                    Self::create_connected_embodiment(
                        &connect_config,
                        cortical_unit_id,
                        token_depth,
                    )
                    .map_err(|e| format!("{e:#}"))
                },
            )
        };

        // Write initial log entry (truncate to clear previous session logs)
        let mut log_file_handle =
            log_manager::open_plugin_log(&log_file, true).context("Failed to open log file")?;
        log_manager::write_plugin_log_line(
            &mut log_file_handle,
            None,
            &format!(
                "Text Controller initialized (tick_rate={}Hz, depth={})",
                config.feagi_tick_hz, token_depth
            ),
        )
        .context("Failed to write to log file")?;

        Ok(Self {
            embodiment: Arc::new(Mutex::new(embodiment)),
            config,
            registration_endpoint,
            token_queue: Arc::new(Mutex::new(VecDeque::new())),
            running: Arc::new(AtomicBool::new(true)),
            tick_period,
            cortical_unit_id,
            channel_index,
            token_depth,
            log_file,
            recovery,
            token_count: Arc::new(Mutex::new(0)),
        })
    }

    /// Enqueue tokens to send (with original text for logging)
    pub fn enqueue_tokens(&self, tokens: Vec<(u32, String)>) {
        let count = tokens.len();

        // Extract text info for logging (first 5 tokens)
        let tokens_text: Vec<String> = tokens
            .iter()
            .take(5)
            .map(|(tid, text)| format!("{}={}", tid, text))
            .collect();

        let text_info = if !tokens_text.is_empty() {
            format!(" ({})", tokens_text.join(", "))
        } else {
            String::new()
        };

        let mut queue = self.token_queue.lock().unwrap();
        queue.extend(tokens);
        let queue_size = queue.len();

        // Log token enqueue with original text
        let _ = log_manager::append_plugin_log(
            &self.log_file,
            None,
            &format!(
                "Enqueued {} token(s), queue size: {}{}",
                count, queue_size, text_info
            ),
        );
    }

    /// Write next token from queue to sensor cache
    /// Returns (true, token_id, text) if a token was written, (false, None, "") if queue is empty
    fn write_next_token_to_cache(&self) -> Result<(bool, Option<u32>, String)> {
        let token_data = {
            let mut queue = self.token_queue.lock().unwrap();
            queue.pop_front()
        };

        if let Some((token_id, text)) = token_data {
            // Encode token ID to MiscData format
            let misc_data = encode_token_id_to_misc_data(token_id, self.token_depth)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to encode token to MiscData")?;

            // Write to sensor cache (this timestamps the write with Instant::now())
            let write_time = Instant::now();

            // Log before write to track timing
            let _ = log_manager::append_plugin_log(
                &self.log_file,
                Some("WRITE"),
                &format!(
                    "Writing token {} (text=\"{}\") to cache at timestamp={:?}",
                    token_id, text, write_time
                ),
            );

            let mut embodiment = self.embodiment.lock().unwrap();
            let mut sensor_cache = embodiment.get_embodiment_mut().get_sensor_cache();

            sensor_cache
                .text_english_input_write(
                    self.cortical_unit_id,
                    self.channel_index,
                    WrappedIOData::MiscData(misc_data),
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to write token to sensor cache")?;

            tracing::debug!(
                "[TextController] Wrote token {} to cache at {:?}",
                token_id,
                write_time
            );
            Ok((true, Some(token_id), text))
        } else {
            Ok((false, None, String::new()))
        }
    }

    /// Process sensor cache and send to FEAGI (only when a new token is written)
    ///
    /// Updates previous_burst after processing to ensure next token is recognized.
    ///
    /// Returns the number of bytes sent.
    fn process_and_send_cache(&mut self) -> Result<usize> {
        // Small delay to ensure token write timestamp is definitely before processing timestamp
        // This guarantees the encoder will recognize the token as updated since previous_burst
        std::thread::sleep(Duration::from_micros(10));

        let time_before_encode = Instant::now();
        let _ = log_manager::append_plugin_log(
            &self.log_file,
            Some("PROCESS"),
            &format!(
                "Processing cache: time_before_encode={:?}",
                time_before_encode
            ),
        );

        // Send encoded sensor data (this encodes and sends in one call)
        let send_result = {
            let mut embodiment = self.embodiment.lock().unwrap();
            embodiment
                .send_encoded_sensor_data()
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to send encoded sensor data to FEAGI")
        };
        if let Err(send_error) = send_result {
            let _ = log_manager::append_plugin_log(
                &self.log_file,
                Some("SEND-ERROR"),
                &send_error.to_string(),
            );

            let rebuilds = self.recovery.rebuilds;
            self.recover("send failed");
            if self.recovery.is_registered() && self.recovery.rebuilds == rebuilds {
                // FEAGI still knows the session: this is a plain send failure.
                return Err(send_error);
            }
            // The session ended: the token is sent again (re-queued) once the agent has registered.
            return Ok(0);
        }

        // Log encoding result with timing
        let time_after_encode = Instant::now();
        let encode_duration = time_after_encode.duration_since(time_before_encode);
        let _ = log_manager::append_plugin_log(
            &self.log_file,
            Some("ENCODE+SEND"),
            &format!("Encoded and sent in {:?}", encode_duration),
        );

        tracing::debug!("[TextController] Sent to FEAGI");
        Ok(100) // Placeholder byte count
    }

    /// Process one burst cycle: write next token to cache and send
    ///
    /// Only processes the cache when a new token is written. The sensor cache's
    /// previous_burst timestamp is updated during processing, ensuring the next
    /// token will be recognized. This prevents re-sending old tokens while ensuring
    /// new tokens are always processed.
    pub fn tick(&mut self) -> Result<bool> {
        if !self.running.load(Ordering::SeqCst) {
            return Ok(false);
        }
        self.maintain_liveness()?;
        // Nothing is written or sent while FEAGI does not know this session; the tokens wait in the queue.
        if !self.recovery.is_registered() {
            return Ok(false);
        }

        // Write next token from queue to cache (if available)
        // Tokens are written immediately when available, maintaining back-to-back semantics
        let tick_start = Instant::now();
        let (token_written, token_id, token_text) = self.write_next_token_to_cache()?;

        // Avoid per-tick idle log spam; only log when a token is processed.
        if token_written {
            let queue_size_after = {
                let queue = self.token_queue.lock().unwrap();
                queue.len()
            };
            if let Some(tid) = token_id {
                let _ = log_manager::append_plugin_log(
                    &self.log_file,
                    Some("TICK"),
                    &format!(
                        "Processing token {} (text=\"{}\"), queue_size_after={}",
                        tid, token_text, queue_size_after
                    ),
                );
            }
        }

        // Only process and send if a new token was written
        // This ensures:
        // 1. Real tokens are sent immediately
        // 2. previous_burst is updated so next token is recognized
        // 3. Old tokens are not re-sent (encoder checks timestamp against previous_burst)
        if token_written {
            let bytes_sent = self.process_and_send_cache()?;

            // If we encoded bytes but dropped on send (backpressure), requeue the token to retry next tick.
            if bytes_sent == 0 {
                if let Some(tid) = token_id {
                    let mut queue = self.token_queue.lock().unwrap();
                    queue.push_front((tid, token_text.clone()));
                    let _ = log_manager::append_plugin_log(
                        &self.log_file,
                        Some("REQUEUE"),
                        &format!(
                            "Re-queued token {} (text=\"{}\") due to drop; queue_size_now={}",
                            tid,
                            token_text,
                            queue.len()
                        ),
                    );
                }
            }

            // Log token send with original text
            if let Some(tid) = token_id {
                let mut count = self.token_count.lock().unwrap();
                *count += 1;
                let token_num = *count;

                // Log every token with original text
                let text_info = if !token_text.is_empty() {
                    format!(", text=\"{}\"", token_text)
                } else {
                    String::new()
                };
                let tick_duration = Instant::now().duration_since(tick_start);
                let _ = log_manager::append_plugin_log(
                    &self.log_file,
                    Some("SUMMARY"),
                    &format!(
                        "Token #{} sent to FEAGI (token_id={}, {} bytes{}) - tick_duration={:?}",
                        token_num, tid, bytes_sent, text_info, tick_duration
                    ),
                );
            }
        }

        Ok(token_written)
    }

    /// Start the controller loop in a background task
    ///
    /// Uses sensor cache to queue tokens and inject them back-to-back at FEAGI tick rate.
    /// The sensor cache ensures:
    /// 1. Tokens are written to cache immediately (back-to-back, maintaining semantic sequence)
    /// 2. Cache is processed once per FEAGI burst cycle (one token per burst)
    /// 3. Tick-rate independence (works correctly at any FEAGI tick rate)
    ///
    /// This method takes `Arc<Mutex<TextController>>` to allow shared mutable access for the loop.
    pub fn start_loop(controller: Arc<Mutex<Self>>) {
        let controller_clone = Arc::clone(&controller);
        tokio::spawn(async move {
            // Get tick_period once at start (constant for controller lifetime)
            let tick_period = {
                let guard = controller_clone.lock().unwrap();
                guard.tick_period
            };

            loop {
                {
                    let mut guard = controller_clone.lock().unwrap();
                    if !guard.running.load(Ordering::SeqCst) {
                        break; // Controller stopped
                    }
                    if let Err(e) = guard.tick() {
                        tracing::error!("[TextController] Error in tick: {:?}", e);
                        let _ = log_manager::append_plugin_log(
                            &guard.log_file,
                            Some("LOOP-ERROR"),
                            &format!("tick error: {}", e),
                        );
                    }
                }

                // Wait for FEAGI tick period before processing next burst
                // This ensures one token per burst cycle while maintaining back-to-back
                // token writing (tokens are written to cache immediately, but cache
                // is processed and sent at FEAGI tick rate).
                tokio::time::sleep(tick_period).await;
            }
            tracing::info!("[TextController] Loop stopped");
        });
    }

    /// Run the controller loop (blocking) - kept for backward compatibility
    #[allow(dead_code)]
    pub fn run_loop(&mut self) -> Result<()> {
        while self.running.load(Ordering::SeqCst) {
            self.tick()?;
            std::thread::sleep(self.tick_period);
        }
        Ok(())
    }

    /// Check if running
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Stop the controller and disconnect from FEAGI
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // A stop cancels recovery and never triggers it.
        self.recovery.stop();
        {
            let mut embodiment = self.embodiment.lock().unwrap();
            let _ = embodiment.request_deregistration_and_disconnect(
                Some("text controller stop requested".to_string()),
                Some(self.config.feagi_connection_timeout_ms),
            );
        }

        // Log stop event
        let token_count = *self.token_count.lock().unwrap();
        let _ = log_manager::append_plugin_log(
            &self.log_file,
            None,
            &format!(
                "Text Controller stopped (total tokens sent: {})",
                token_count
            ),
        );

        // Client will auto-deregister on Drop
        tracing::info!("[TextController] Stopping controller");
    }
}

/// Create text encoder config from desktop settings
pub fn build_text_config(
    agent_id: String,
    cortical_unit_id: u8, // Cortical unit index (which unit of this type)
    net_cfg: &crate::feagi_network_config::FeagiNetworkConfig,
) -> TextEncoderConfig {
    TextEncoderConfig {
        agent_id,
        agent_descriptor_manufacturer: net_cfg.agent_descriptor_manufacturer.clone(),
        agent_descriptor_name: net_cfg.text_controller_agent_name.clone(),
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    fn temp_log() -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "text_ctrl_test_{}.log",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        p
    }

    fn minimal_config(host: &str, api_port: u16) -> TextEncoderConfig {
        TextEncoderConfig {
            agent_id: "test-agent".to_string(),
            agent_descriptor_manufacturer: "Test".to_string(),
            agent_descriptor_name: "text-test".to_string(),
            agent_descriptor_version: 1,
            cortical_unit_id: 0,
            feagi_host: host.to_string(),
            feagi_api_port: api_port,
            feagi_zmq_registration_port: 0,
            feagi_zmq_sensory_port: 0,
            feagi_tick_hz: 30,
            feagi_heartbeat_interval_s: 1.0,
            feagi_connection_timeout_ms: 2000,
            feagi_registration_retries: 3,
        }
    }

    #[tokio::test]
    async fn ensure_text_does_not_create_when_id_list_probe_times_out() {
        let server = MockServer::start();
        let mut cfg = minimal_config(&server.host(), server.port());
        cfg.feagi_connection_timeout_ms = 150;

        server.mock(|when, then| {
            when.method(GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .delay(std::time::Duration::from_secs(2))
                .json_body(serde_json::json!({ "cortical_ids": [] }));
        });
        let create = server.mock(|when, then| {
            when.method(POST).path("/v1/cortical_area/cortical_area");
            then.status(200);
        });

        let result = ensure_text_english_input_cortical_area_via_api(
            &cfg,
            FrameChangeHandling::Absolute,
            &temp_log(),
        )
        .await;
        assert!(result.is_err(), "probe timeout must fail closed");
        let err = result.err().expect("error").to_string();
        assert!(
            err.contains("FEAGI is unresponsive"),
            "timeout must surface as unresponsive, got {err}"
        );
        create.assert_hits(0);
    }
}
