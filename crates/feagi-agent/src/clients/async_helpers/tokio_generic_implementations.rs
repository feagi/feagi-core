//! Tokio runtime helpers (adapter layer) for `feagi-agent`.
//!
//! These helpers are intentionally runtime-specific and feature-gated.
//! They drive the runtime-agnostic `SessionStateMachine` and execute the produced
//! actions using poll-based `feagi-io` client implementations.
//!
//! Design constraints:
//! - Sleep/backoff for transient transport backpressure (e.g. ZMQ `EAGAIN`) uses [`TokioDriverConfig`]
//!   (`poll_interval` and `SessionTimingConfig`).
//! - ZMQ and WebSocket are first-class via `TransportProtocolEndpoint`
//!
//! @cursor:critical-path

use std::time::{Duration, Instant};

use crate::command_and_control::agent_embodiment_configuration_message::AgentEmbodimentConfigurationMessage;
use crate::command_and_control::FeagiMessage;
use feagi_io::traits_and_enums::client::FeagiClientRequesterProperties;
use feagi_io::traits_and_enums::client::{FeagiClient, FeagiClientPusher, FeagiClientSubscriber};
use feagi_io::traits_and_enums::shared::FeagiEndpointState;
use feagi_io::FeagiNetworkError;
use feagi_sensorimotor::configuration::jsonable::JSONInputOutputDefinition;
use feagi_sensorimotor::ConnectorCache;

use crate::clients::recovery::{
    RebuildableSession, SessionRecoveryState, SessionSupervisor, SupervisedSession,
    SupervisedTickReport,
};
use crate::clients::{
    NowMs, SessionAction, SessionEvent, SessionInit, SessionPhase, SessionStateMachine,
    SessionTimingConfig,
};
use crate::{AgentCapabilities, AgentDescriptor, AuthToken, FeagiAgentError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensoryRateNegotiationPolicy {
    Strict,
    CapAndWarn,
}

#[derive(Debug, Clone)]
pub struct SensoryRateNegotiationConfig {
    pub requested_sensory_rate_hz: f64,
    pub feagi_api_host: String,
    pub feagi_api_port: u16,
    pub api_timeout: Duration,
    pub policy: SensoryRateNegotiationPolicy,
}

/// Tokio driver policy (provided by caller/config).
#[derive(Debug, Clone)]
pub struct TokioDriverConfig {
    /// Poll cadence used by async loops in this module.
    pub poll_interval: Duration,
    /// Timing policy forwarded into the runtime-agnostic state machine.
    pub timing: SessionTimingConfig,
    /// Optional sensory-rate negotiation policy applied after registration.
    pub sensory_rate_negotiation: Option<SensoryRateNegotiationConfig>,
}

/// Result of one sensory encode + publish attempt ([`TokioEmbodimentAgent::send_stored_sensor_data_with_outcome`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensoryPublishResult {
    /// Payload was accepted by the transport (e.g. ZMQ `PUSH` succeeded).
    Published,
    /// Send was skipped because the negotiated minimum interval had not elapsed.
    RateLimitedSkip,
    /// Non-blocking transport stayed busy after bounded retries (e.g. ZMQ `EAGAIN`); nothing sent.
    DroppedTransientBackpressure,
}

fn is_transient_zmq_publish_would_block(err: &FeagiNetworkError) -> bool {
    matches!(
        err,
        FeagiNetworkError::SendFailed(msg) if msg.contains("Socket would block")
    )
}

/// Consecutive sensory frames dropped because the transport stayed busy.
///
/// A peer that is gone (e.g. FEAGI restarted) keeps the socket busy on every
/// publish, so logging each drop floods the log. The streak is logged when it
/// starts and once more, with its length, when a publish gets through.
#[derive(Debug, Default)]
struct BusyDropStreak {
    dropped: u64,
}

impl BusyDropStreak {
    /// Count one drop. Returns true for the first drop of a streak.
    fn record_drop(&mut self) -> bool {
        self.dropped = self.dropped.saturating_add(1);
        self.dropped == 1
    }

    /// End the streak. Returns its length when frames had been dropped.
    fn record_publish(&mut self) -> Option<u64> {
        let dropped = std::mem::take(&mut self.dropped);
        (dropped > 0).then_some(dropped)
    }
}

/// Bounded retry for ZMQ `DONTWAIT` / `EAGAIN` using [`TokioDriverConfig`] timing only.
fn publish_sensor_payload_with_transient_retry(
    pusher: &mut dyn FeagiClientPusher,
    data: &[u8],
    driver: &TokioDriverConfig,
) -> Result<bool, FeagiAgentError> {
    let poll_ms = driver.poll_interval.as_millis().max(1) as u64;
    let budget_ms = driver
        .timing
        .registration_deadline_ms
        .unwrap_or_else(|| driver.timing.heartbeat_interval_ms.saturating_mul(4));
    let max_attempts = (budget_ms / poll_ms).clamp(16, 128) as usize;
    let pause = (driver.poll_interval / 8).max(driver.poll_interval / 64);

    let mut saw_would_block = false;
    for attempt in 0..max_attempts {
        match pusher.publish_data(data) {
            Ok(()) => return Ok(true),
            Err(e) if is_transient_zmq_publish_would_block(&e) => {
                saw_would_block = true;
                if attempt + 1 < max_attempts {
                    std::thread::sleep(pause);
                }
            }
            Err(e) => return Err(FeagiAgentError::from(e)),
        }
    }
    if saw_would_block {
        return Ok(false);
    }
    Err(FeagiAgentError::Other(
        "Sensory publish retry exhausted unexpectedly".to_string(),
    ))
}

/// Display plus `Error::source` chain.
///
/// `reqwest::Error`'s `Display` is only `error sending request for url (...)`.
/// The timeout, reset, or refusal is on the source chain.
fn transport_error_detail(err: &dyn std::error::Error) -> String {
    let mut detail = err.to_string();
    let mut source = err.source();
    while let Some(inner) = source {
        detail.push_str(": ");
        detail.push_str(&inner.to_string());
        source = inner.source();
    }
    detail
}

/// Tokio adapter over the runtime-agnostic session state machine.
///
/// This type is appropriate for desktop/server apps (e.g., Tauri) that already run Tokio.
pub struct TokioEmbodimentAgent {
    sm: SessionStateMachine,
    driver: TokioDriverConfig,
    base: Instant,

    control: crate::clients::CommandControlAgent,
    sensor_pusher: Option<Box<dyn FeagiClientPusher>>,
    motor_subscriber: Option<Box<dyn FeagiClientSubscriber>>,

    embodiment: ConnectorCache,
    effective_sensory_rate_hz: Option<f64>,
    min_sensory_send_interval: Option<Duration>,
    last_sensor_payload_sent_at: Option<Instant>,
    capped_sensory_frame_count: u64,
    busy_drop_streak: BusyDropStreak,
    last_motor_burst_id: Option<u16>,
    /// Set when the command/control link failed while the session was live (the FEAGI side may
    /// not know). Cleared by the next registration.
    control_lost: bool,
    /// State reported while not registered, written by the recovery supervisor.
    recovery_state: SessionRecoveryState,
    /// Permanent agent UUIDv7 sent at every registration (including rebuilds). `None` registers
    /// as a legacy agent. Set only by [`Self::with_agent_uuid`]; never generated here.
    agent_uuid: Option<uuid::Uuid>,
    /// Digest of the `ConfigurationAccepted` whose assignments this agent baked into its
    /// encoders and decoders and acknowledged. Cleared at every re-registration.
    applied_assignment_digest: Option<String>,
}

impl TokioEmbodimentAgent {
    /// Create a new, unconnected agent session.
    ///
    /// This constructor does not perform any network I/O. Call `connect_and_register_spin()`
    /// (sync, busy-wait) or use `new_connect_and_register()` (async) to establish a session.
    pub fn new_unconnected(
        registration_endpoint: Box<dyn FeagiClientRequesterProperties>,
        agent_descriptor: AgentDescriptor,
        auth_token: AuthToken,
        requested_capabilities: Vec<AgentCapabilities>,
        driver: TokioDriverConfig,
    ) -> Self {
        let init = SessionInit {
            agent_descriptor,
            auth_token,
            requested_capabilities,
            timing: driver.timing.clone(),
        };
        Self {
            sm: SessionStateMachine::new(init),
            driver,
            base: Instant::now(),
            control: crate::clients::CommandControlAgent::new(registration_endpoint),
            sensor_pusher: None,
            motor_subscriber: None,
            embodiment: ConnectorCache::new(),
            effective_sensory_rate_hz: None,
            min_sensory_send_interval: None,
            last_sensor_payload_sent_at: None,
            capped_sensory_frame_count: 0,
            busy_drop_streak: BusyDropStreak::default(),
            last_motor_burst_id: None,
            control_lost: false,
            recovery_state: SessionRecoveryState::Reconnecting,
            agent_uuid: None,
            applied_assignment_digest: None,
        }
    }

    /// Opt in to sending the agent's permanent UUIDv7 at registration (default: none, a legacy
    /// agent). Only version-7 UUIDs are accepted. The caller owns creating and keeping the
    /// UUID; this client never generates or stores one.
    pub fn with_agent_uuid(mut self, agent_uuid: uuid::Uuid) -> Result<Self, FeagiAgentError> {
        crate::command_and_control::agent_registration_message::RegistrationRequest::check_agent_uuid(
            &agent_uuid,
        )?;
        self.agent_uuid = Some(agent_uuid);
        Ok(self)
    }

    /// Opt in to declaring `io_index_assignment` at registration (default off). The agent then
    /// applies the unit indexes FEAGI assigns (encoders and decoders are baked with them, the
    /// device registrations and the caller's local indexes stay unchanged) and acknowledges
    /// them, from `tick`, the sensor send and the motor poll. Needs [`Self::with_agent_uuid`]:
    /// FEAGI assigns indexes only to agents with a permanent UUID.
    pub fn with_io_index_assignment(mut self, enabled: bool) -> Self {
        self.control = self.control.with_io_index_assignment(enabled);
        self
    }

    /// Unit indexes of the last `ConfigurationAccepted`, if one arrived.
    pub fn last_io_assignments(
        &self,
    ) -> Option<
        &[crate::command_and_control::agent_embodiment_configuration_message::IoIndexAssignment],
    > {
        self.control.last_io_assignments()
    }

    /// Digest of the last `ConfigurationAccepted`, if one arrived.
    pub fn last_io_assignment_digest(&self) -> Option<&str> {
        self.control.last_io_assignment_digest()
    }

    /// Tell FEAGI the last received assignments are applied (call after rebuilding encoders and
    /// decoders with the assigned unit indexes). This agent does both itself, see
    /// [`Self::apply_pending_io_assignments`]; call this only after baking by hand.
    pub fn acknowledge_io_assignments(&mut self) -> Result<(), FeagiAgentError> {
        self.control.acknowledge_io_assignments()
    }

    /// Bake the encoders and decoders with the unit indexes of a new `ConfigurationAccepted`
    /// and acknowledge it, so FEAGI ends the session's data gate. Returns `true` when it
    /// applied one. Runs on its own from `tick`, the sensor send and the motor poll; calling
    /// it again is cheap and does nothing until a new `ConfigurationAccepted` arrives.
    pub fn apply_pending_io_assignments(&mut self) -> Result<bool, FeagiAgentError> {
        let Some(digest) = self.control.last_io_assignment_digest().map(str::to_string) else {
            return Ok(false);
        };
        if self.applied_assignment_digest.as_deref() == Some(digest.as_str()) {
            return Ok(false);
        }
        let overrides: Vec<feagi_sensorimotor::IoIndexOverride> = self
            .control
            .last_io_assignments()
            .unwrap_or_default()
            .iter()
            .map(|a| feagi_sensorimotor::IoIndexOverride {
                is_input: a.direction == "input",
                unit_key: a.unit.clone(),
                local_index: a.local_index,
                assigned_index: a.assigned_index,
            })
            .collect();
        self.embodiment.apply_io_index_overrides(&overrides)?;
        self.control.acknowledge_io_assignments()?;
        self.applied_assignment_digest = Some(digest);
        Ok(true)
    }

    /// The assignments this agent applied (local index to assigned index), empty until FEAGI
    /// sent a `ConfigurationAccepted` and it was applied.
    pub fn applied_io_assignments(
        &self,
    ) -> &[crate::command_and_control::agent_embodiment_configuration_message::IoIndexAssignment]
    {
        if self.applied_assignment_digest.is_some() {
            self.control.last_io_assignments().unwrap_or_default()
        } else {
            &[]
        }
    }

    /// The last `ConfigurationRefused`, if one arrived.
    pub fn last_configuration_refusal(&self) -> Option<&crate::clients::ConfigurationRefusal> {
        self.control.last_configuration_refusal()
    }

    /// Synchronously connect and register by driving the session state machine in a busy loop.
    ///
    /// This method performs **no sleeping**. It is deterministic and leaves scheduling policy
    /// to the caller/OS. It is suitable for environments that cannot `await` (or prefer explicit
    /// scheduling), but it may spin briefly while waiting for network progress.
    pub fn connect_and_register_spin(&mut self) -> Result<(), FeagiAgentError> {
        let mut pending_actions = self.sm.start_connect(0);
        loop {
            self.execute_actions(&pending_actions)?;
            pending_actions = self.poll_and_step()?;

            match self.sm.phase() {
                SessionPhase::Active => {
                    // Rate negotiation reads simulation_timestep over HTTP. It must finish
                    // before AgentConfigurationDetails so health_check does not race a
                    // later cortical auto-create. The configuration ACK is the ZMQ reply
                    // and is sent as soon as FEAGI stores the payload.
                    self.apply_sensory_rate_negotiation_blocking()?;
                    self.send_agent_configuration_details()?;
                    return Ok(());
                }
                SessionPhase::Failed => {
                    return Err(FeagiAgentError::ConnectionFailed(
                        self.sm.last_error().unwrap_or("session failed").to_string(),
                    ));
                }
                _ => {
                    std::thread::yield_now();
                }
            }
        }
    }

    /// Create, connect, and register an agent session.
    ///
    /// `driver.poll_interval` and `driver.timing` MUST come from centralized configuration.
    pub async fn new_connect_and_register(
        registration_endpoint: Box<dyn FeagiClientRequesterProperties>,
        agent_descriptor: AgentDescriptor,
        auth_token: AuthToken,
        requested_capabilities: Vec<AgentCapabilities>,
        driver: TokioDriverConfig,
    ) -> Result<Self, FeagiAgentError> {
        let mut agent = Self::new_unconnected(
            registration_endpoint,
            agent_descriptor,
            auth_token,
            requested_capabilities,
            driver,
        );

        let mut pending_actions = agent.sm.start_connect(0);
        loop {
            agent.execute_actions(&pending_actions)?;
            pending_actions = agent.poll_and_step()?;

            match agent.sm.phase() {
                SessionPhase::Active => {
                    // See `connect_and_register_spin`: negotiate before device configuration
                    // so health_check does not race cortical auto-create.
                    agent.apply_sensory_rate_negotiation_async().await?;
                    agent.send_agent_configuration_details()?;
                    return Ok(agent);
                }
                SessionPhase::Failed => {
                    return Err(FeagiAgentError::ConnectionFailed(
                        agent
                            .sm
                            .last_error()
                            .unwrap_or("session failed")
                            .to_string(),
                    ));
                }
                _ => {
                    tokio::time::sleep(agent.driver.poll_interval).await;
                }
            }
        }
    }

    pub fn get_embodiment(&self) -> &ConnectorCache {
        &self.embodiment
    }

    pub fn get_embodiment_mut(&mut self) -> &mut ConnectorCache {
        &mut self.embodiment
    }

    /// True while FEAGI knows this session: registered, data channels active, and no command/
    /// control failure seen since. False after FEAGI ended the session (a genome load does) or
    /// the link was lost, until the agent registers again.
    pub fn is_registered(&self) -> bool {
        *self.sm.phase() == SessionPhase::Active && !self.control_lost
    }

    /// Session state for callers and UIs: `Registered` while [`Self::is_registered`], otherwise
    /// what the recovery supervisor last reported (`Reconnecting` until it reports
    /// `CannotReach`; an agent that never connected is `Reconnecting`).
    pub fn session_state(&self) -> SessionRecoveryState {
        if self.is_registered() {
            SessionRecoveryState::Registered
        } else {
            self.recovery_state
        }
    }

    /// One supervised tick: progress the session, and when it is not registered re-register
    /// (with the same descriptor, capabilities and device registrations) as `supervisor`
    /// decides. `now_ms` is a monotonic millisecond clock; use [`Self::supervised_tick`] for
    /// this agent's own clock.
    ///
    /// A re-registration blocks the calling thread for up to the supervisor's
    /// `rebuild_timeout_ms`; call from a thread that may block (`spawn_blocking` under Tokio).
    pub fn supervised_tick_at(
        &mut self,
        supervisor: &mut SessionSupervisor,
        now_ms: u64,
    ) -> SupervisedTickReport {
        supervisor.tick(self, now_ms)
    }

    /// [`Self::supervised_tick_at`] on this agent's own clock.
    pub fn supervised_tick(&mut self, supervisor: &mut SessionSupervisor) -> SupervisedTickReport {
        let now_ms = self.now_ms();
        self.supervised_tick_at(supervisor, now_ms)
    }

    /// Like [`Self::supervised_tick_at`], with the driver's health snapshot for this tick, so
    /// FEAGI restarts and genome loads that no message announced still cause a re-registration
    /// when the supervisor's policy enables those triggers.
    pub fn supervised_tick_with_health(
        &mut self,
        supervisor: &mut SessionSupervisor,
        health: Result<crate::clients::recovery::HealthSnapshot, FeagiAgentError>,
        now_ms: u64,
    ) -> SupervisedTickReport {
        supervisor.tick_with_health(self, Some(health), now_ms)
    }

    /// Tear down the current session and register again, waiting at most `timeout_ms`.
    ///
    /// The agent keeps what it needs: the descriptor, auth token and capabilities (state
    /// machine), and the device registrations (the connector cache, re-sent after registration).
    /// Blocks the calling thread (sleeps `poll_interval` between polls).
    pub fn rebuild_with_timeout(
        &mut self,
        reason: &str,
        timeout_ms: u64,
    ) -> Result<(), FeagiAgentError> {
        tracing::info!(target: "feagi_agent", "re-registering: {reason}");
        // A session FEAGI may still know gets a bounded deregistration first, so the new one is
        // not refused as AlreadyRegistered. FEAGI already ended it when status is NotRegistered.
        if !self.control_lost
            && matches!(
                self.control.registration_status(),
                crate::clients::AgentRegistrationStatus::Registered(_, _)
            )
        {
            if let Err(e) = self
                .request_deregistration_and_disconnect(Some(reason.to_string()), Some(timeout_ms))
            {
                tracing::debug!(target: "feagi_agent", "pre-rebuild deregistration: {e}");
            }
        }
        let _ = self.force_disconnect_transports();
        self.control.reset_connection();
        self.applied_assignment_digest = None;
        self.sensor_pusher = None;
        self.motor_subscriber = None;
        self.min_sensory_send_interval = None;
        self.last_sensor_payload_sent_at = None;
        self.capped_sensory_frame_count = 0;
        self.busy_drop_streak = BusyDropStreak::default();
        self.last_motor_burst_id = None;
        self.control_lost = false;

        let start_ms = self.now_ms();
        let mut pending_actions = self.sm.start_connect(start_ms);
        loop {
            self.execute_actions(&pending_actions)?;
            pending_actions = self.poll_and_step()?;
            match self.sm.phase() {
                SessionPhase::Active => {
                    self.apply_sensory_rate_negotiation_blocking()?;
                    self.send_agent_configuration_details()?;
                    return Ok(());
                }
                SessionPhase::Failed => {
                    return Err(FeagiAgentError::ConnectionFailed(
                        self.sm.last_error().unwrap_or("session failed").to_string(),
                    ));
                }
                _ => {}
            }
            if self.now_ms().saturating_sub(start_ms) >= timeout_ms {
                return Err(FeagiAgentError::ConnectionFailed(
                    "re-registration timed out".to_string(),
                ));
            }
            std::thread::sleep(self.driver.poll_interval);
        }
    }

    fn not_registered_error(&self) -> FeagiAgentError {
        FeagiAgentError::NotRegistered(match self.sm.phase() {
            SessionPhase::Failed => format!(
                "session failed: {}",
                self.sm.last_error().unwrap_or("unknown")
            ),
            _ if self.control_lost => "command/control link lost".to_string(),
            _ => "FEAGI ended this session".to_string(),
        })
    }

    /// Send current device registrations over command/control after successful registration.
    ///
    /// FEAGI server uses this configuration payload to auto-create missing cortical areas.
    /// This call waits for a heartbeat acknowledgment to ensure FEAGI ingested the payload
    /// before the agent starts streaming sensory data.
    fn send_agent_configuration_details(&mut self) -> Result<(), FeagiAgentError> {
        let device_regs_json = self
            .embodiment
            .export_device_registrations_as_config_json()?;
        let device_definition: JSONInputOutputDefinition = serde_json::from_value(device_regs_json)
            .map_err(|e| {
                FeagiAgentError::UnableToSendData(format!(
                    "Failed to serialize connector cache device registrations: {}",
                    e
                ))
            })?;
        let message = FeagiMessage::AgentConfiguration(
            AgentEmbodimentConfigurationMessage::AgentConfigurationDetails(device_definition),
        );
        self.control.send_message(message, 0)?;

        let start_ms = self.now_ms();
        loop {
            let (_state, maybe_message) = self.control.poll_for_messages()?;
            if let Some(FeagiMessage::HeartBeat) = maybe_message {
                return Ok(());
            }

            if let Some(deadline_ms) = self.driver.timing.registration_deadline_ms {
                if self.now_ms().saturating_sub(start_ms) >= deadline_ms {
                    return Err(FeagiAgentError::ConnectionFailed(
                        "Timed out waiting for FEAGI acknowledgment of AgentConfigurationDetails"
                            .to_string(),
                    ));
                }
                std::thread::yield_now();
                continue;
            }

            return Ok(());
        }
    }

    /// Drive one tick of session maintenance (poll + step + execute actions).
    ///
    /// Returns [`FeagiAgentError::NotRegistered`] when the session is not live (FEAGI ended it
    /// or the link was lost). A supervised tick turns that into a re-registration.
    pub fn tick(&mut self) -> Result<(), FeagiAgentError> {
        let actions = self.poll_and_step()?;
        self.execute_actions(&actions)?;
        self.apply_pending_io_assignments()?;
        if self.control_lost || matches!(self.sm.phase(), SessionPhase::Idle | SessionPhase::Failed)
        {
            return Err(self.not_registered_error());
        }
        Ok(())
    }

    /// Encode all registered sensors and publish the payload, reporting whether bytes left the client.
    ///
    /// On ZMQ/WebSocket non-blocking busy conditions, retries using [`TokioDriverConfig::poll_interval`]
    /// and session timing bounds before returning [`SensoryPublishResult::DroppedTransientBackpressure`].
    pub fn send_stored_sensor_data_with_outcome(
        &mut self,
    ) -> Result<SensoryPublishResult, FeagiAgentError> {
        // Progress session maintenance (heartbeat, channel state, etc.) deterministically.
        self.tick()?;

        let Some(session_id) = self.sm.session_id() else {
            return Err(self.not_registered_error());
        };
        let Some(pusher) = self.sensor_pusher.as_mut() else {
            return Err(FeagiAgentError::ConnectionFailed(
                "No sensory channel active".to_string(),
            ));
        };

        match pusher.poll() {
            FeagiEndpointState::ActiveWaiting => {}
            FeagiEndpointState::Inactive => {
                return Err(FeagiAgentError::UnableToSendData(
                    "Cannot send to inactive sensory socket".to_string(),
                ));
            }
            FeagiEndpointState::Pending => {
                return Err(FeagiAgentError::UnableToSendData(
                    "Cannot send to pending sensory socket".to_string(),
                ));
            }
            FeagiEndpointState::ActiveHasData => {
                return Err(FeagiAgentError::UnableToSendData(
                    "Sensory socket unexpectedly has data".to_string(),
                ));
            }
            FeagiEndpointState::Errored(e) => {
                return Err(FeagiAgentError::from(e.clone()));
            }
        }

        let now = Instant::now();
        if let (Some(min_interval), Some(last_sent)) = (
            self.min_sensory_send_interval,
            self.last_sensor_payload_sent_at,
        ) {
            if now.saturating_duration_since(last_sent) < min_interval {
                self.capped_sensory_frame_count = self.capped_sensory_frame_count.saturating_add(1);
                if self.capped_sensory_frame_count <= 10
                    || self.capped_sensory_frame_count.is_multiple_of(100)
                {
                    tracing::warn!(
                        "[feagi-agent] Sensory send capped at {:.2}Hz (skipped_total={})",
                        self.effective_sensory_rate_hz.unwrap_or(0.0),
                        self.capped_sensory_frame_count
                    );
                }
                return Ok(SensoryPublishResult::RateLimitedSkip);
            }
        }

        let mut sensors = self.embodiment.get_sensor_cache();
        sensors.encode_all_sensors_to_neurons(now)?;
        sensors.encode_neurons_to_bytes()?;
        let bytes = sensors.get_feagi_byte_container_mut();
        bytes.set_agent_identifier(session_id)?;
        let payload = bytes.get_byte_ref();
        let sent =
            publish_sensor_payload_with_transient_retry(pusher.as_mut(), payload, &self.driver)?;
        if sent {
            self.last_sensor_payload_sent_at = Some(now);
            if let Some(dropped) = self.busy_drop_streak.record_publish() {
                tracing::debug!(
                    target: "feagi_agent",
                    dropped,
                    "Sensory publish: transport accepting again after dropping frames"
                );
            }
            Ok(SensoryPublishResult::Published)
        } else {
            if self.busy_drop_streak.record_drop() {
                tracing::debug!(
                    target: "feagi_agent",
                    "Sensory publish: transport busy after retries; dropping frames until it recovers"
                );
            }
            Ok(SensoryPublishResult::DroppedTransientBackpressure)
        }
    }

    /// Encode all registered sensors and publish the payload.
    pub fn send_stored_sensor_data(&mut self) -> Result<(), FeagiAgentError> {
        self.send_stored_sensor_data_with_outcome().map(|_| ())
    }

    /// Compatibility alias for downstream code that used the old blocking API.
    pub fn send_encoded_sensor_data(&mut self) -> Result<(), FeagiAgentError> {
        self.send_stored_sensor_data()
    }

    /// Same as [`Self::send_encoded_sensor_data`], with explicit publish outcome for telemetry/UI.
    pub fn send_encoded_sensor_data_with_outcome(
        &mut self,
    ) -> Result<SensoryPublishResult, FeagiAgentError> {
        self.send_stored_sensor_data_with_outcome()
    }

    /// Compatibility alias for downstream code that used the old blocking API.
    pub fn tick_liveness(&mut self) -> Result<(), FeagiAgentError> {
        self.tick()
    }

    /// Poll motor stream once and decode a single payload into the motor cache.
    pub fn poll_and_decode_motor_data(&mut self) -> Result<bool, FeagiAgentError> {
        self.poll_and_decode_motor_once()
    }

    /// Like [`Self::poll_and_decode_motor_data`], but returns the 16-bit burst id of the decoded
    /// frame (`Some(id)`), or `None` when no frame was decoded. Consumes exactly one frame per
    /// call, so draining in a loop sees every frame in order; feed ids to
    /// [`crate::clients::FrameSequenceTracker`] to detect frames lost in transport.
    pub fn poll_and_decode_motor_data_with_burst_id(
        &mut self,
    ) -> Result<Option<u16>, FeagiAgentError> {
        if self.poll_and_decode_motor_once()? {
            Ok(self.last_motor_burst_id)
        } else {
            Ok(None)
        }
    }

    /// Burst id of the most recently consumed motor frame, if any.
    pub fn last_motor_burst_id(&self) -> Option<u16> {
        self.last_motor_burst_id
    }

    /// Await and decode the next available motor frame (using driver poll interval).
    pub async fn await_motor_data(&mut self) -> Result<(), FeagiAgentError> {
        loop {
            if self.poll_and_decode_motor_once()? {
                return Ok(());
            }
            tokio::time::sleep(self.driver.poll_interval).await;
        }
    }

    /// Request graceful deregistration (best-effort).
    pub fn request_deregistration(
        &mut self,
        reason: Option<String>,
    ) -> Result<(), FeagiAgentError> {
        self.request_deregistration_and_disconnect(
            reason,
            self.driver.timing.registration_deadline_ms,
        )
    }

    /// Request deregistration and wait (bounded) for terminal state, then force disconnect transports.
    ///
    /// `deadline_ms` must come from caller/config policy; no hardcoded timeout is used.
    pub fn request_deregistration_and_disconnect(
        &mut self,
        reason: Option<String>,
        deadline_ms: Option<u64>,
    ) -> Result<(), FeagiAgentError> {
        let actions = self.sm.start_deregister(reason);
        self.execute_actions(&actions)?;

        let start_ms = self.now_ms();
        loop {
            let pending = self.poll_and_step()?;
            self.execute_actions(&pending)?;

            match self.sm.phase() {
                SessionPhase::Idle => break,
                SessionPhase::Failed => {
                    let msg = self
                        .sm
                        .last_error()
                        .unwrap_or("deregistration failed")
                        .to_string();
                    self.force_disconnect_transports()?;
                    return Err(FeagiAgentError::ConnectionFailed(msg));
                }
                _ => {}
            }

            if let Some(limit_ms) = deadline_ms {
                if self.now_ms().saturating_sub(start_ms) >= limit_ms {
                    self.force_disconnect_transports()?;
                    return Err(FeagiAgentError::ConnectionFailed(
                        "deregistration deadline exceeded".to_string(),
                    ));
                }
            } else {
                // Deterministic single-step behavior without policy deadline.
                break;
            }

            std::thread::yield_now();
        }

        self.force_disconnect_transports()?;
        Ok(())
    }

    /// Replace this session with a freshly constructed/connected one.
    ///
    /// This helper standardizes reconnect orchestration:
    /// 1) best-effort deregistration + transport teardown of current session
    /// 2) construct replacement session via caller-provided factory
    /// 3) atomically swap `self` with replacement
    ///
    /// The factory should return an already connected/registered session.
    pub fn reconnect_with_replacement_session<F, E>(
        &mut self,
        reason: Option<String>,
        teardown_deadline_ms: Option<u64>,
        mut replacement_factory: F,
    ) -> Result<(), FeagiAgentError>
    where
        F: FnMut() -> Result<TokioEmbodimentAgent, E>,
        E: std::fmt::Display,
    {
        let teardown_result =
            self.request_deregistration_and_disconnect(reason, teardown_deadline_ms);
        if let Err(error) = &teardown_result {
            tracing::warn!(
                "[feagi-agent] reconnect pre-teardown reported non-fatal error: {}",
                error
            );
        }

        let replacement = replacement_factory().map_err(|error| {
            let mut message = format!("failed to create replacement session: {}", error);
            if let Err(teardown_error) = teardown_result {
                message = format!(
                    "{}; pre-reconnect teardown error: {}",
                    message, teardown_error
                );
            }
            FeagiAgentError::ConnectionFailed(message)
        })?;

        *self = replacement;
        Ok(())
    }

    fn now_ms(&self) -> NowMs {
        self.base.elapsed().as_millis() as u64
    }

    fn poll_and_step(&mut self) -> Result<Vec<SessionAction>, FeagiAgentError> {
        let mut events: Vec<SessionEvent> = Vec::new();

        let was_active = *self.sm.phase() == SessionPhase::Active;
        match self.control.poll_for_messages() {
            Ok((state, message)) => {
                events.push(SessionEvent::ControlObserved {
                    state: state.clone(),
                    message,
                });
            }
            Err(FeagiAgentError::ConnectionFailed(detail)) if was_active => {
                // The command/control socket failed under a live session: it is lost.
                tracing::warn!(target: "feagi_agent", "command/control link lost: {detail}");
                self.control_lost = true;
            }
            Err(_) => {}
        }

        let sensor_state = self
            .sensor_pusher
            .as_mut()
            .map(|p| p.poll().clone())
            .unwrap_or(FeagiEndpointState::Inactive);
        let motor_state = self
            .motor_subscriber
            .as_mut()
            .map(|s| s.poll().clone())
            .unwrap_or(FeagiEndpointState::Inactive);
        events.push(SessionEvent::SensorObserved {
            state: sensor_state.clone(),
        });
        events.push(SessionEvent::MotorObserved {
            state: motor_state.clone(),
        });

        let actions = self.sm.step(self.now_ms(), &events);
        self.sm
            .try_mark_data_channels_active(&sensor_state, &motor_state);
        Ok(actions)
    }

    fn poll_and_decode_motor_once(&mut self) -> Result<bool, FeagiAgentError> {
        self.apply_pending_io_assignments()?;
        let Some(sub) = self.motor_subscriber.as_mut() else {
            return Ok(false);
        };
        let state = sub.poll().clone();
        match state {
            FeagiEndpointState::ActiveHasData => {
                let payload = sub.consume_retrieved_data()?.to_vec();
                let mut motor_cache = self.embodiment.get_motor_cache();
                motor_cache
                    .get_feagi_byte_container_mut()
                    .try_write_data_by_copy_and_verify(&payload)?;
                self.last_motor_burst_id = Some(crate::clients::burst_id_of_frame(
                    motor_cache.get_feagi_byte_container(),
                )?);
                let had_neural_data = motor_cache.try_decode_bytes_to_neural_data()?;
                if had_neural_data {
                    motor_cache.try_decode_neural_data_into_cache(Instant::now())?;
                    return Ok(true);
                }
                Ok(false)
            }
            FeagiEndpointState::Errored(e) => Err(FeagiAgentError::from(e)),
            _ => Ok(false),
        }
    }

    fn execute_actions(&mut self, actions: &[SessionAction]) -> Result<(), FeagiAgentError> {
        for action in actions {
            match action {
                SessionAction::ControlRequestConnect => {
                    self.control.request_connect()?;
                }
                SessionAction::ControlSendRegistration {
                    agent_descriptor,
                    auth_token,
                    requested_capabilities,
                } => {
                    self.control.request_registration_with_uuid(
                        agent_descriptor.clone(),
                        auth_token.clone(),
                        requested_capabilities.clone(),
                        self.agent_uuid,
                    )?;
                }
                SessionAction::ControlSendHeartbeat => {
                    self.control.send_heartbeat()?;
                }
                SessionAction::ControlSendDeregistration { reason } => {
                    self.control.request_deregistration(reason.clone())?;
                }
                SessionAction::SensorConnectTo { endpoint } => {
                    let props = endpoint.try_create_boxed_client_pusher_properties()?;
                    let mut pusher = props.as_boxed_client_pusher();
                    pusher.request_connect()?;
                    self.sensor_pusher = Some(pusher);
                }
                SessionAction::MotorConnectTo { endpoint } => {
                    let props = endpoint.try_create_boxed_client_subscriber_properties()?;
                    let mut sub = props.as_boxed_client_subscriber();
                    sub.request_connect()?;
                    self.motor_subscriber = Some(sub);
                }
            }
        }
        Ok(())
    }

    /// Close a data socket during teardown.
    ///
    /// `Inactive` is already closed. `Errored` uses the endpoint's error-ack close.
    /// An active socket uses `request_disconnect`.
    fn disconnect_open_client(client: &mut dyn FeagiClient) -> Result<(), FeagiAgentError> {
        let state = client.poll().clone();
        match state {
            FeagiEndpointState::Inactive => Ok(()),
            FeagiEndpointState::Errored(_) => client
                .confirm_error_and_close()
                .map_err(FeagiAgentError::from),
            FeagiEndpointState::ActiveWaiting | FeagiEndpointState::ActiveHasData => {
                client.request_disconnect().map_err(FeagiAgentError::from)
            }
            FeagiEndpointState::Pending => {
                client.request_disconnect().map_err(FeagiAgentError::from)
            }
        }
    }

    fn force_disconnect_transports(&mut self) -> Result<(), FeagiAgentError> {
        let mut first_error: Option<FeagiAgentError> = None;

        if let Some(pusher) = self.sensor_pusher.as_mut() {
            if let Err(e) = Self::disconnect_open_client(pusher.as_mut()) {
                if first_error.is_none() {
                    first_error = Some(e);
                }
            }
        }
        if let Some(sub) = self.motor_subscriber.as_mut() {
            if let Err(e) = Self::disconnect_open_client(sub.as_mut()) {
                if first_error.is_none() {
                    first_error = Some(e);
                }
            }
        }
        if let Err(e) = self.control.request_disconnect() {
            if first_error.is_none() {
                first_error = Some(e);
            }
        }

        self.sensor_pusher = None;
        self.motor_subscriber = None;

        if let Some(err) = first_error {
            return Err(err);
        }
        Ok(())
    }

    fn health_check_url(config: &SensoryRateNegotiationConfig) -> String {
        format!(
            "http://{}:{}/v1/system/health_check",
            config.feagi_api_host, config.feagi_api_port
        )
    }

    fn simulation_timestep_url(config: &SensoryRateNegotiationConfig) -> String {
        format!(
            "http://{}:{}/v1/burst_engine/simulation_timestep",
            config.feagi_api_host, config.feagi_api_port
        )
    }

    fn parse_effective_rate_hz_from_health(
        payload: &serde_json::Value,
    ) -> Result<f64, FeagiAgentError> {
        let timestep = payload
            .get("simulation_timestep")
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| {
                FeagiAgentError::ConnectionFailed(
                    "FEAGI health_check missing simulation_timestep".to_string(),
                )
            })?;
        if !timestep.is_finite() || timestep <= 0.0 {
            return Err(FeagiAgentError::ConnectionFailed(format!(
                "FEAGI health_check returned invalid simulation_timestep={}",
                timestep
            )));
        }
        Ok(1.0 / timestep)
    }

    fn apply_effective_sensory_rate_hz(&mut self, effective_rate_hz: f64) {
        self.effective_sensory_rate_hz = Some(effective_rate_hz);
        self.min_sensory_send_interval = Some(Duration::from_secs_f64(1.0 / effective_rate_hz));
        self.last_sensor_payload_sent_at = None;
        self.capped_sensory_frame_count = 0;
    }

    fn apply_negotiated_rate_policy(
        &mut self,
        config: &SensoryRateNegotiationConfig,
        effective_rate_hz: f64,
    ) -> Result<(), FeagiAgentError> {
        const RATE_EPSILON_HZ: f64 = 0.01;
        if effective_rate_hz + RATE_EPSILON_HZ >= config.requested_sensory_rate_hz {
            self.apply_effective_sensory_rate_hz(config.requested_sensory_rate_hz);
            return Ok(());
        }
        match config.policy {
            SensoryRateNegotiationPolicy::Strict => Err(FeagiAgentError::ConnectionFailed(
                format!(
                    "FEAGI denied requested sensory rate increase. requested={:.2}Hz effective={:.2}Hz",
                    config.requested_sensory_rate_hz, effective_rate_hz
                ),
            )),
            SensoryRateNegotiationPolicy::CapAndWarn => {
                tracing::warn!(
                    "[feagi-agent] Requested sensory rate {:.2}Hz capped to FEAGI {:.2}Hz",
                    config.requested_sensory_rate_hz,
                    effective_rate_hz
                );
                self.apply_effective_sensory_rate_hz(effective_rate_hz);
                Ok(())
            }
        }
    }

    async fn apply_sensory_rate_negotiation_async(&mut self) -> Result<(), FeagiAgentError> {
        let Some(config) = self.driver.sensory_rate_negotiation.clone() else {
            return Ok(());
        };
        if !config.requested_sensory_rate_hz.is_finite() || config.requested_sensory_rate_hz <= 0.0
        {
            return Err(FeagiAgentError::ConnectionFailed(format!(
                "Invalid requested_sensory_rate_hz={}",
                config.requested_sensory_rate_hz
            )));
        }

        let client = reqwest::Client::builder()
            .timeout(config.api_timeout)
            .build()
            .map_err(|e| {
                FeagiAgentError::ConnectionFailed(format!("HTTP client init failed: {e}"))
            })?;
        let health_url = Self::health_check_url(&config);
        let health_response = client.get(&health_url).send().await.map_err(|e| {
            FeagiAgentError::ConnectionFailed(format!(
                "health_check request failed: {}",
                transport_error_detail(&e)
            ))
        })?;
        let health_json = health_response
            .json::<serde_json::Value>()
            .await
            .map_err(|e| {
                FeagiAgentError::ConnectionFailed(format!("health_check parse failed: {e}"))
            })?;
        let current_rate_hz = Self::parse_effective_rate_hz_from_health(&health_json)?;

        const RATE_EPSILON_HZ: f64 = 0.01;
        if current_rate_hz + RATE_EPSILON_HZ >= config.requested_sensory_rate_hz {
            return self.apply_negotiated_rate_policy(&config, current_rate_hz);
        }

        let update_url = Self::simulation_timestep_url(&config);
        let timestep = 1.0 / config.requested_sensory_rate_hz;
        let update_result = client
            .post(&update_url)
            .json(&serde_json::json!({ "simulation_timestep": timestep }))
            .send()
            .await;
        if let Err(err) = update_result {
            return self.apply_negotiated_rate_policy(&config, current_rate_hz).map(|_| {
                tracing::warn!(
                    "[feagi-agent] FEAGI rate update request failed, keeping effective rate {:.2}Hz: {}",
                    current_rate_hz,
                    err
                );
            });
        }

        let health_after = client.get(&health_url).send().await.map_err(|e| {
            FeagiAgentError::ConnectionFailed(format!(
                "post-update health_check failed: {}",
                transport_error_detail(&e)
            ))
        })?;
        let health_after_json = health_after
            .json::<serde_json::Value>()
            .await
            .map_err(|e| {
                FeagiAgentError::ConnectionFailed(format!(
                    "post-update health_check parse failed: {e}"
                ))
            })?;
        let updated_rate_hz = Self::parse_effective_rate_hz_from_health(&health_after_json)?;
        self.apply_negotiated_rate_policy(&config, updated_rate_hz)
    }

    fn apply_sensory_rate_negotiation_blocking(&mut self) -> Result<(), FeagiAgentError> {
        let Some(config) = self.driver.sensory_rate_negotiation.clone() else {
            return Ok(());
        };
        if !config.requested_sensory_rate_hz.is_finite() || config.requested_sensory_rate_hz <= 0.0
        {
            return Err(FeagiAgentError::ConnectionFailed(format!(
                "Invalid requested_sensory_rate_hz={}",
                config.requested_sensory_rate_hz
            )));
        }

        // reqwest::blocking internally owns a runtime for DNS/connectivity helpers.
        // Dropping that runtime inside a Tokio async worker thread can panic.
        // If we are inside Tokio, run blocking HTTP on a plain thread.
        let effective_rate_hz = if tokio::runtime::Handle::try_current().is_ok() {
            let cfg = config.clone();
            std::thread::spawn(move || Self::negotiate_effective_rate_blocking_http(&cfg))
                .join()
                .map_err(|_| {
                    FeagiAgentError::ConnectionFailed(
                        "sensory rate negotiation thread panicked".to_string(),
                    )
                })??
        } else {
            Self::negotiate_effective_rate_blocking_http(&config)?
        };

        self.apply_negotiated_rate_policy(&config, effective_rate_hz)
    }

    fn negotiate_effective_rate_blocking_http(
        config: &SensoryRateNegotiationConfig,
    ) -> Result<f64, FeagiAgentError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(config.api_timeout)
            .build()
            .map_err(|e| {
                FeagiAgentError::ConnectionFailed(format!("HTTP client init failed: {e}"))
            })?;
        let health_url = Self::health_check_url(config);
        let health_response = client.get(&health_url).send().map_err(|e| {
            FeagiAgentError::ConnectionFailed(format!(
                "health_check request failed: {}",
                transport_error_detail(&e)
            ))
        })?;
        let health_json = health_response.json::<serde_json::Value>().map_err(|e| {
            FeagiAgentError::ConnectionFailed(format!("health_check parse failed: {e}"))
        })?;
        let current_rate_hz = Self::parse_effective_rate_hz_from_health(&health_json)?;

        const RATE_EPSILON_HZ: f64 = 0.01;
        if current_rate_hz + RATE_EPSILON_HZ >= config.requested_sensory_rate_hz {
            return Ok(current_rate_hz);
        }

        let update_url = Self::simulation_timestep_url(config);
        let timestep = 1.0 / config.requested_sensory_rate_hz;
        let update_result = client
            .post(&update_url)
            .json(&serde_json::json!({ "simulation_timestep": timestep }))
            .send();
        if let Err(err) = update_result {
            tracing::warn!(
                "[feagi-agent] FEAGI rate update request failed, keeping effective rate {:.2}Hz: {}",
                current_rate_hz,
                err
            );
            return Ok(current_rate_hz);
        }

        let health_after = client.get(&health_url).send().map_err(|e| {
            FeagiAgentError::ConnectionFailed(format!(
                "post-update health_check failed: {}",
                transport_error_detail(&e)
            ))
        })?;
        let health_after_json = health_after.json::<serde_json::Value>().map_err(|e| {
            FeagiAgentError::ConnectionFailed(format!("post-update health_check parse failed: {e}"))
        })?;
        let updated_rate_hz = Self::parse_effective_rate_hz_from_health(&health_after_json)?;
        Ok(updated_rate_hz)
    }
}

impl RebuildableSession for TokioEmbodimentAgent {
    /// Re-register with the kept descriptor, capabilities and device registrations. Needs
    /// `driver.timing.registration_deadline_ms` as the bound; use
    /// [`TokioEmbodimentAgent::rebuild_with_timeout`] to pass one.
    fn rebuild(&mut self, reason: &str) -> Result<(), FeagiAgentError> {
        let Some(timeout_ms) = self.driver.timing.registration_deadline_ms else {
            return Err(FeagiAgentError::Other(
                "rebuild needs timing.registration_deadline_ms (no unbounded waits)".to_string(),
            ));
        };
        self.rebuild_with_timeout(reason, timeout_ms)
    }
}

impl SupervisedSession for TokioEmbodimentAgent {
    fn is_registered(&self) -> bool {
        TokioEmbodimentAgent::is_registered(self)
    }

    fn poll_session(&mut self) -> Result<(), FeagiAgentError> {
        self.tick()
    }

    fn rebuild_session(&mut self, reason: &str, timeout_ms: u64) -> Result<(), FeagiAgentError> {
        self.rebuild_with_timeout(reason, timeout_ms)
    }

    fn note_recovery_state(&mut self, state: SessionRecoveryState) {
        self.recovery_state = state;
    }
}

#[cfg(test)]
mod tests {
    use super::{transport_error_detail, BusyDropStreak};
    use std::error::Error;
    use std::fmt;

    #[derive(Debug)]
    struct ChainError {
        message: &'static str,
        source: Option<Box<dyn Error + Send + Sync>>,
    }

    impl fmt::Display for ChainError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.message)
        }
    }

    impl Error for ChainError {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.source
                .as_ref()
                .map(|inner| inner.as_ref() as &(dyn Error + 'static))
        }
    }

    #[test]
    fn transport_error_detail_includes_source_chain() {
        let err = ChainError {
            message: "error sending request for url (http://127.0.0.1:8000/v1/system/health_check)",
            source: Some(Box::new(ChainError {
                message: "operation timed out",
                source: None,
            })),
        };
        let detail = transport_error_detail(&err);
        assert!(detail.contains("error sending request"));
        assert!(detail.contains("operation timed out"), "detail={detail}");
    }

    #[test]
    fn busy_drop_streak_reports_only_its_start_and_its_length() {
        let mut streak = BusyDropStreak::default();
        assert_eq!(streak.record_publish(), None);
        assert!(streak.record_drop());
        assert!(!streak.record_drop());
        assert!(!streak.record_drop());
        assert_eq!(streak.record_publish(), Some(3));
        assert_eq!(streak.record_publish(), None);
        // A new streak logs its start again.
        assert!(streak.record_drop());
        assert_eq!(streak.record_publish(), Some(1));
    }
}
