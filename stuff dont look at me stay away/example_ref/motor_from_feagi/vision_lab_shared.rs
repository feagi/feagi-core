// Copyright 2025 Neuraville Inc.
// All Rights Reserved - Proprietary

//! Shared Vision Lab controller lifecycle.

use crate::plugins::session_recovery::{recovery_for, AgentRecoveryBoxed};
use anyhow::{Context, Result};
use feagi_agent::clients::async_helpers::tokio_generic_implementations::{
    TokioDriverConfig, TokioEmbodimentAgent,
};
use feagi_agent::clients::SessionTimingConfig;
use feagi_agent::{AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::FeagiZmqClientRequesterProperties;
use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

const AUTH_TOKEN_LENGTH: usize = 32;
const IDLE_POLLS_BEFORE_CLEAR: u64 = 120;
const GAP_LOG_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct VisionLabBaseConfig {
    pub agent_descriptor_manufacturer: String,
    pub agent_descriptor_name: String,
    pub agent_descriptor_version: u32,
    pub cortical_unit_id: u8,
    pub feagi_host: String,
    pub feagi_zmq_registration_port: u16,
    pub feagi_heartbeat_interval_s: f64,
    pub feagi_connection_timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VisionLabConnectionStatus {
    pub controller_running: bool,
    pub last_motor_bundle_wall_ms: u64,
    pub controller_started_wall_ms: u64,
}

pub trait VisionLabMode: Clone + Send + 'static {
    type Frame: serde::Serialize + Clone + Send + 'static;

    fn register_decoders(
        mode: &Self,
        embodiment: &mut TokioEmbodimentAgent,
        cortical_unit: CorticalUnitIndex,
    ) -> Result<()>;
    fn build_frame(
        &self,
        embodiment: &TokioEmbodimentAgent,
        cortical_unit: CorticalUnitIndex,
    ) -> Result<Option<Self::Frame>>;
    fn empty_clear_frame(&self, width: u32, height: u32) -> Result<Self::Frame>;
    fn frame_dimensions(frame: &Self::Frame) -> (u32, u32);
    fn sparse_point_count(frame: &Self::Frame) -> usize;
    fn tauri_event_name() -> &'static str;
    fn mode_label() -> &'static str;
}

pub trait VisionLabControllerHandle: Send {
    fn tick(&mut self) -> Result<()>;
    fn stop(&mut self);
    fn is_running(&self) -> bool;
    fn get_connection_status(&self) -> VisionLabConnectionStatus;
    fn mode_label(&self) -> &'static str;
}

pub struct VisionLabController<M: VisionLabMode> {
    base_config: VisionLabBaseConfig,
    mode: M,
    embodiment: TokioEmbodimentAgent,
    cortical_unit_id: CorticalUnitIndex,
    running: Arc<AtomicBool>,
    controller_started_wall_ms: u64,
    last_motor_bundle_wall_ms: Arc<AtomicU64>,
    app_handle: AppHandle,
    /// FEAGI ended the session or restarted: the shared supervisor registers again (see `session_recovery`).
    recovery: AgentRecoveryBoxed,
    emitted_ui_frames: u64,
    no_motor_polls: u64,
    no_decoded_frames: u64,
    last_frame_dims: Option<(u32, u32)>,
    emitted_clear_for_idle_streak: bool,
    last_no_motor_log_at: Option<Instant>,
    last_no_decoded_log_at: Option<Instant>,
    last_motor_bundle_at: Option<Instant>,
    last_decoded_frame_at: Option<Instant>,
}

impl<M: VisionLabMode> VisionLabController<M> {
    fn create_connected_embodiment(
        base_config: &VisionLabBaseConfig,
        mode: &M,
        cortical_unit_id: CorticalUnitIndex,
    ) -> Result<TokioEmbodimentAgent> {
        let agent_descriptor = AgentDescriptor::new(
            &base_config.agent_descriptor_manufacturer,
            &base_config.agent_descriptor_name,
            base_config.agent_descriptor_version,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("Invalid AgentDescriptor configuration for Vision Lab mode")?;
        let auth_token = AuthToken::new([0u8; AUTH_TOKEN_LENGTH]);

        let registration_endpoint = format!(
            "tcp://{}:{}",
            base_config.feagi_host, base_config.feagi_zmq_registration_port
        );
        let registration_properties = Box::new(
            FeagiZmqClientRequesterProperties::new(&registration_endpoint)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to create Vision Lab registration endpoint")?,
        );

        let heartbeat_interval_ms = u64::try_from(
            Duration::from_secs_f64(base_config.feagi_heartbeat_interval_s).as_millis(),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("Vision Lab heartbeat interval out of range")?;

        let driver = TokioDriverConfig {
            poll_interval: Duration::from_millis(base_config.feagi_connection_timeout_ms),
            timing: SessionTimingConfig {
                heartbeat_interval_ms,
                registration_deadline_ms: Some(base_config.feagi_connection_timeout_ms),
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

        M::register_decoders(mode, &mut embodiment, cortical_unit_id)?;
        embodiment
            .connect_and_register_spin()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .with_context(|| {
                format!(
                    "Failed to connect Vision Lab {} controller to FEAGI",
                    M::mode_label()
                )
            })?;
        Ok(embodiment)
    }

    pub fn new(base_config: VisionLabBaseConfig, mode: M, app_handle: AppHandle) -> Result<Self> {
        let cortical_unit_id = CorticalUnitIndex::from(u16::from(base_config.cortical_unit_id));
        let embodiment = Self::create_connected_embodiment(&base_config, &mode, cortical_unit_id)?;
        let started_ms = now_ms()?;
        let recovery = {
            let (connect_config, connect_mode) = (base_config.clone(), mode.clone());
            recovery_for(
                "vision-lab",
                base_config.feagi_connection_timeout_ms,
                // The start path again: the modes create no area of their own (their output areas come
                // from the genome), so the start path is the registration of the decoders.
                || Ok(()),
                move || {
                    Self::create_connected_embodiment(
                        &connect_config,
                        &connect_mode,
                        cortical_unit_id,
                    )
                    .map_err(|e| format!("{e:#}"))
                },
            )
        };

        let controller = Self {
            base_config,
            mode,
            embodiment,
            cortical_unit_id,
            running: Arc::new(AtomicBool::new(true)),
            controller_started_wall_ms: started_ms,
            last_motor_bundle_wall_ms: Arc::new(AtomicU64::new(0)),
            app_handle,
            recovery,
            emitted_ui_frames: 0,
            no_motor_polls: 0,
            no_decoded_frames: 0,
            last_frame_dims: None,
            emitted_clear_for_idle_streak: false,
            last_no_motor_log_at: None,
            last_no_decoded_log_at: None,
            last_motor_bundle_at: None,
            last_decoded_frame_at: None,
        };
        controller.log_frontend(format!(
            "[VISION-LAB-{}] controller initialized unit_index={}",
            M::mode_label(),
            controller.base_config.cortical_unit_id
        ));
        Ok(controller)
    }

    fn log_frontend(&self, line: impl Into<String>) {
        let _ = self.app_handle.emit(
            "vision-lab-controller-log",
            serde_json::json!({
                "stream": "backend",
                "line": line.into(),
            }),
        );
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // A stop cancels recovery and never triggers it.
        self.recovery.stop();
        let _ = self.embodiment.request_deregistration_and_disconnect(
            Some(format!("vision lab {} stop requested", M::mode_label())),
            Some(self.base_config.feagi_connection_timeout_ms),
        );
    }

    pub fn get_connection_status(&self) -> VisionLabConnectionStatus {
        VisionLabConnectionStatus {
            controller_running: self.is_running(),
            last_motor_bundle_wall_ms: self.last_motor_bundle_wall_ms.load(Ordering::SeqCst),
            controller_started_wall_ms: self.controller_started_wall_ms,
        }
    }

    /// One supervised tick: re-registers when FEAGI ended the session, as the shared policy
    /// allows. True when a rebuild registered.
    fn recover(&mut self, reason: &str) -> bool {
        let before = self.recovery.rebuilds;
        self.recovery.tick(&mut self.embodiment);
        let rebuilt = self.recovery.rebuilds != before;
        if rebuilt {
            self.log_frontend(format!(
                "[VISION-LAB-{}] registered with FEAGI again ({reason})",
                M::mode_label()
            ));
        }
        rebuilt
    }

    pub fn tick(&mut self) -> Result<()> {
        if !self.is_running() {
            return Ok(());
        }

        // FEAGI ended this session (a genome load, a restart): nothing is polled until the shared
        // supervisor has registered again.
        if !self.embodiment.is_registered() {
            self.recover("session ended");
            return Ok(());
        }
        if let Err(error) = self
            .embodiment
            .tick()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .with_context(|| format!("Vision Lab {} liveness tick failed", M::mode_label()))
        {
            self.log_frontend(format!(
                "[VISION-LAB-{}] liveness tick failed: {:#}",
                M::mode_label(),
                error
            ));
            let rebuilt = self.recover("liveness tick failed");
            if rebuilt || !self.recovery.is_registered() {
                return Ok(());
            }
            return Err(error);
        }

        let had_motor_frame = match self
            .embodiment
            .poll_and_decode_motor_data()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .with_context(|| format!("Vision Lab {} failed polling motor data", M::mode_label()))
        {
            Ok(value) => value,
            Err(error) => {
                if self.recover("motor polling failed") {
                    self.embodiment
                        .poll_and_decode_motor_data()
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .with_context(|| {
                            format!(
                                "Vision Lab {} failed polling motor data after reconnect",
                                M::mode_label()
                            )
                        })?
                } else if !self.recovery.is_registered() {
                    return Ok(());
                } else {
                    return Err(error);
                }
            }
        };

        if !had_motor_frame {
            self.no_motor_polls = self.no_motor_polls.saturating_add(1);
            if !self.emitted_clear_for_idle_streak && self.no_motor_polls >= IDLE_POLLS_BEFORE_CLEAR
            {
                if let Some((width, height)) = self.last_frame_dims {
                    let empty_frame = self.mode.empty_clear_frame(width, height)?;
                    self.app_handle
                        .emit(M::tauri_event_name(), &empty_frame)
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .with_context(|| {
                            format!("Failed to emit clear {} event", M::tauri_event_name())
                        })?;
                    self.emitted_clear_for_idle_streak = true;
                    self.log_frontend(format!(
                        "[VISION-LAB-{}] emitted clear frame after idle motor gap (polls={})",
                        M::mode_label(),
                        self.no_motor_polls
                    ));
                }
            }
            let idle_for = self
                .last_motor_bundle_at
                .map(|last| last.elapsed())
                .unwrap_or_default();
            let should_log_gap = idle_for >= GAP_LOG_INTERVAL
                && self
                    .last_no_motor_log_at
                    .is_none_or(|last| last.elapsed() >= GAP_LOG_INTERVAL);
            if should_log_gap {
                self.last_no_motor_log_at = Some(Instant::now());
                self.log_frontend(format!(
                    "[VISION-LAB-{}] no motor data for {:.2}s (consecutive polls={})",
                    M::mode_label(),
                    idle_for.as_secs_f64(),
                    self.no_motor_polls,
                ));
            }
            return Ok(());
        }
        self.last_motor_bundle_at = Some(Instant::now());
        self.no_motor_polls = 0;
        self.emitted_clear_for_idle_streak = false;
        self.last_motor_bundle_wall_ms
            .store(now_ms()?, Ordering::SeqCst);

        if let Some(frame) = self
            .mode
            .build_frame(&self.embodiment, self.cortical_unit_id)?
        {
            self.emitted_ui_frames = self.emitted_ui_frames.saturating_add(1);
            self.no_decoded_frames = 0;
            self.last_no_decoded_log_at = None;
            self.emitted_clear_for_idle_streak = false;
            self.last_frame_dims = Some(M::frame_dimensions(&frame));
            self.last_decoded_frame_at = Some(Instant::now());
            self.app_handle
                .emit(M::tauri_event_name(), &frame)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .with_context(|| format!("Failed to emit {} event", M::tauri_event_name()))?;
            if self.emitted_ui_frames <= 3 || self.emitted_ui_frames % 200 == 0 {
                let (width, height) = M::frame_dimensions(&frame);
                self.log_frontend(format!(
                    "[VISION-LAB-{}] emitted frame #{} dims={}x{} sparse={}",
                    M::mode_label(),
                    self.emitted_ui_frames,
                    width,
                    height,
                    M::sparse_point_count(&frame)
                ));
            }
        } else {
            self.no_decoded_frames = self.no_decoded_frames.saturating_add(1);
            if !self.emitted_clear_for_idle_streak
                && self.no_decoded_frames >= IDLE_POLLS_BEFORE_CLEAR
            {
                if let Some((width, height)) = self.last_frame_dims {
                    let empty_frame = self.mode.empty_clear_frame(width, height)?;
                    self.app_handle
                        .emit(M::tauri_event_name(), &empty_frame)
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .with_context(|| {
                            format!("Failed to emit clear {} event", M::tauri_event_name())
                        })?;
                    self.emitted_clear_for_idle_streak = true;
                    self.log_frontend(format!(
                        "[VISION-LAB-{}] emitted clear frame after idle decode gap (polls={})",
                        M::mode_label(),
                        self.no_decoded_frames
                    ));
                }
            }
            let decode_idle_for = self
                .last_decoded_frame_at
                .map(|last| last.elapsed())
                .unwrap_or_default();
            let should_log_decode_gap = decode_idle_for >= GAP_LOG_INTERVAL
                && self
                    .last_no_decoded_log_at
                    .is_none_or(|last| last.elapsed() >= GAP_LOG_INTERVAL);
            if should_log_decode_gap {
                self.last_no_decoded_log_at = Some(Instant::now());
                self.log_frontend(format!(
                    "[VISION-LAB-{}] no decodable frame for {:.2}s (consecutive polls={})",
                    M::mode_label(),
                    decode_idle_for.as_secs_f64(),
                    self.no_decoded_frames,
                ));
            }
        }
        Ok(())
    }
}

impl<M: VisionLabMode> VisionLabControllerHandle for VisionLabController<M> {
    fn tick(&mut self) -> Result<()> {
        Self::tick(self)
    }

    fn stop(&mut self) {
        Self::stop(self)
    }

    fn is_running(&self) -> bool {
        Self::is_running(self)
    }

    fn get_connection_status(&self) -> VisionLabConnectionStatus {
        Self::get_connection_status(self)
    }

    fn mode_label(&self) -> &'static str {
        M::mode_label()
    }
}

pub type VisionLabControllerSlot = Arc<Mutex<Option<Box<dyn VisionLabControllerHandle>>>>;

pub fn run_vision_lab_controller_loop(
    controller_slot: VisionLabControllerSlot,
    app_handle: AppHandle,
    poll_duration: Duration,
) {
    tokio::task::spawn_blocking(move || loop {
        let should_continue = {
            let mut guard = match controller_slot.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            match guard.as_mut() {
                None => false,
                Some(controller) => {
                    if !controller.is_running() {
                        false
                    } else {
                        match controller.tick() {
                            Ok(()) => true,
                            Err(e) => {
                                let _ = app_handle.emit(
                                        "vision-lab-controller-log",
                                        serde_json::json!({
                                            "stream": "backend",
                                            "line": format!("[VISION-LAB-{}] tick error: {e:#}", controller.mode_label()),
                                        }),
                                    );
                                controller.stop();
                                false
                            }
                        }
                    }
                }
            }
        };

        if !should_continue {
            break;
        }
        thread::sleep(poll_duration);
    });
}

pub fn now_ms() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("System clock is before UNIX epoch")
}
