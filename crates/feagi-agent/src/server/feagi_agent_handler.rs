use crate::command_and_control::agent_embodiment_configuration_message::{
    assignment_digest, AgentEmbodimentConfigurationMessage, IoIndexAssignment,
};
use crate::command_and_control::agent_registration_message::{
    AgentRegistrationMessage, DeregistrationResponse, RegistrationRequest, RegistrationResponse,
};
use crate::command_and_control::FeagiMessage;
use crate::server::auth::AgentAuth;
use crate::server::wrappers::{
    CommandControlWrapper, MotorTranslator, SensorTranslator, VisualizationTranslator,
};
use crate::{AgentCapabilities, AgentDescriptor, FeagiAgentError};
use feagi_io::traits_and_enums::server::{
    FeagiServerPublisher, FeagiServerPublisherProperties, FeagiServerPuller,
    FeagiServerPullerProperties, FeagiServerRouterProperties,
};
use feagi_io::traits_and_enums::shared::{
    TransportProtocolEndpoint, TransportProtocolImplementation,
};
use feagi_io::AgentID;
use feagi_serialization::FeagiByteContainer;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tracing::{debug, error, info, warn};
use uuid::Uuid;

type CommandServerIndex = usize;

/// Round result: the delivering slot with its data, plus slots that errored before it.
type RoundResult<T> = (Option<(usize, T)>, Vec<(usize, String)>);

/// Server-side liveness configuration for command/control sessions.
///
/// `heartbeat_timeout` defines when a client is considered stale if FEAGI
/// receives nothing from it (no command/control message and no sensory data).
/// Data FEAGI pushes to the client never counts as client activity.
/// `stale_check_interval` controls how often stale scans run during polling.
#[derive(Debug, Clone)]
pub struct AgentLivenessConfig {
    pub heartbeat_timeout: Duration,
    pub stale_check_interval: Duration,
}

impl Default for AgentLivenessConfig {
    fn default() -> Self {
        Self {
            heartbeat_timeout: Duration::from_secs(30),
            stale_check_interval: Duration::from_secs(1),
        }
    }
}

/// How FEAGI tells agents apart across reconnects.
///
/// An agent that sent a permanent UUIDv7 is keyed by it. An agent that sent none (legacy) is
/// keyed by its descriptor, as before. The two kinds never replace each other, and two UUID
/// agents with the same descriptor coexist.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AgentIdentityKey {
    Uuid(Uuid),
    LegacyDescriptor(AgentDescriptor),
}

impl AgentIdentityKey {
    /// Identity of a registration request, or `Err` when it carries a UUID that is not
    /// version 7.
    pub fn from_request(request: &RegistrationRequest) -> Result<Self, FeagiAgentError> {
        match request.agent_uuid() {
            Some(uuid) => {
                RegistrationRequest::check_agent_uuid(&uuid)?;
                Ok(Self::Uuid(uuid))
            }
            None => Ok(Self::LegacyDescriptor(request.agent_descriptor().clone())),
        }
    }

    /// The permanent id, if this identity has one.
    pub fn uuid(&self) -> Option<Uuid> {
        match self {
            Self::Uuid(uuid) => Some(*uuid),
            Self::LegacyDescriptor(_) => None,
        }
    }
}

/// Why a session's device configuration was refused (kept while the session stays refused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRefusalSummary {
    /// Stable machine code of the refusal.
    pub error_code: String,
    /// Number of declared areas that clashed.
    pub clash_count: usize,
}

/// Why FEAGI holds a session's data back: no sensory frame is delivered and no motor
/// subscription exists while a session has a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionGateReason {
    /// The device configuration was refused (nothing was changed).
    Refused(SessionRefusalSummary),
    /// The configuration was accepted with unit indexes different from the declared ones; the
    /// agent must confirm (`AssignmentsApplied` with this digest) that it uses them.
    AwaitingAssignmentAck { digest: String },
}

/// Assignment set last applied for a session and whether the agent confirmed it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionAssignmentState {
    digest: String,
    acked: bool,
}

/// Pull frames until one comes from a session that is not gated; frames of gated sessions
/// are consumed and dropped. Gives up after `limit` pulls so a flood cannot hold the caller.
fn first_frame_from_unrefused_session<T>(
    refused: &HashMap<AgentID, SessionGateReason>,
    limit: usize,
    mut next: impl FnMut() -> Option<(AgentID, T)>,
) -> Option<T> {
    for _ in 0..limit {
        let (agent_id, frame) = next()?;
        if !refused.contains_key(&agent_id) {
            return Some(frame);
        }
    }
    None
}

/// The connected session a new registration replaces: the one with an equal identity key.
pub fn find_session_to_replace<'a>(
    sessions: impl IntoIterator<Item = (AgentID, &'a AgentIdentityKey)>,
    new_key: &AgentIdentityKey,
) -> Option<AgentID> {
    sessions
        .into_iter()
        .find_map(|(id, key)| (key == new_key).then_some(id))
}

/// Point-in-time liveness view of one registered agent.
///
/// Produced by [`FeagiAgentHandler::get_agent_liveness`] for diagnostics. All ages in a
/// single call are measured against the same [`Instant`], so entries are directly
/// comparable with each other and with [`AgentLivenessConfig::heartbeat_timeout`].
#[derive(Debug, Clone)]
pub struct AgentLivenessRecord {
    pub agent_id: AgentID,
    pub descriptor: AgentDescriptor,
    pub capabilities: Vec<AgentCapabilities>,
    /// Time since the agent last sent anything to FEAGI: a command/control message
    /// or a sensory payload. Outbound motor/visualization pushes from FEAGI do not
    /// count, so a client that is gone but still receives pushes keeps climbing. This
    /// is the value [`FeagiAgentHandler::try_prune_stale_agents`] compares against
    /// the timeout.
    /// `None` means the handler holds no activity entry for a registered agent, which
    /// is an internal inconsistency rather than a fresh agent, and is reported as such
    /// instead of being rendered as zero age.
    pub last_activity_age: Option<Duration>,
    /// Time since the agent itself last sent a command/control message (heartbeat,
    /// configuration). `None` when no such message was ever recorded, which means the
    /// agent has produced no liveness signal of its own since registration.
    pub last_command_control_age: Option<Duration>,
}

pub struct FeagiAgentHandler {
    agent_auth_backend: Box<dyn AgentAuth>,
    available_publishers: Vec<Box<dyn FeagiServerPublisherProperties>>,
    available_pullers: Vec<Box<dyn FeagiServerPullerProperties>>,
    command_control_servers: Vec<CommandControlWrapper>,

    all_registered_agents: HashMap<AgentID, (AgentDescriptor, Vec<AgentCapabilities>)>,
    agent_mapping_to_command_control_server_index: HashMap<AgentID, CommandServerIndex>,
    /// Last time FEAGI received anything from the agent: any command/control
    /// message or any sensory payload (and the registration itself). Outbound
    /// motor/visualization pushes never refresh it. This is the clock the stale
    /// pruner compares against `heartbeat_timeout`.
    last_inbound_activity_by_agent: HashMap<AgentID, Instant>,
    /// Last inbound command/control activity from the agent (heartbeats,
    /// device registration payloads, etc.). **Not** updated when FEAGI pushes
    /// motor/visualization/sensor traffic, so it does not spuriously reset the
    /// duplicate-registration guard while a zombie motor session still receives
    /// outbound motor ticks.
    last_command_control_activity_by_agent: HashMap<AgentID, Instant>,
    sensors: HashMap<AgentID, SensorTranslator>,
    motors: HashMap<AgentID, MotorTranslator>,
    visualizations: HashMap<AgentID, VisualizationTranslator>,
    sensor_poll_cursor: usize,
    liveness_config: AgentLivenessConfig,
    last_stale_check_at: Instant,

    // this stuff is likely redundant
    // REST STUFF
    /// Device registrations by AgentDescriptor (REST API configuration storage)
    device_registrations_by_descriptor: HashMap<AgentDescriptor, serde_json::Value>,
    /// Agent ID (base64) by AgentDescriptor (for REST→WebSocket bridging)
    agent_id_by_descriptor: HashMap<AgentDescriptor, String>,
    /// Identity key of every connected session.
    agent_identity_by_session: HashMap<AgentID, AgentIdentityKey>,
    /// Device registrations by identity; survives session teardown.
    device_registrations_by_identity: HashMap<AgentIdentityKey, serde_json::Value>,
    /// Last session id (base64) bound to each identity.
    session_id_by_identity: HashMap<AgentIdentityKey, String>,
    /// Device registrations by AgentID (active connections)
    device_registrations_by_agent: HashMap<AgentID, serde_json::Value>,
    /// Device registration payloads received via AgentConfiguration and awaiting
    /// immediate FEAGI runtime processing (e.g., IO cortical auto-create).
    pending_agent_configurations: Vec<(AgentID, serde_json::Value)>,
    /// Sessions whose data FEAGI holds back: configuration refused, or assignments not yet
    /// confirmed by the agent. A gated session stays registered but its sensory frames are
    /// dropped and it gets no motor subscription until the gate clears (a later accepted
    /// configuration, the matching `AssignmentsApplied`) or it deregisters.
    session_gates: HashMap<AgentID, SessionGateReason>,
    /// The blob each session declared (local unit indexes), kept apart from the stored
    /// registrations, which carry the assigned indexes once reconciled. Allocator input.
    declared_registrations_by_agent: HashMap<AgentID, serde_json::Value>,
    /// Declared (local) blob of each UUID identity; survives session teardown.
    declared_registrations_by_identity: HashMap<AgentIdentityKey, serde_json::Value>,
    /// Assignment digest per session and whether the agent confirmed it.
    assignment_state: HashMap<AgentID, SessionAssignmentState>,
    /// Digest of the `ConfigurationAccepted` last sent to each session (dedupe).
    accepted_sent_digest: HashMap<AgentID, String>,
    /// Sessions already logged for taking the legacy path despite a UUID.
    legacy_path_logged: HashSet<AgentID>,
    /// Protocol features each session declared at registration; cleared on deregistration.
    session_protocol_features: HashMap<AgentID, Vec<String>>,
}

impl FeagiAgentHandler {
    pub fn new(agent_auth_backend: Box<dyn AgentAuth>) -> FeagiAgentHandler {
        Self::new_with_liveness_config(agent_auth_backend, AgentLivenessConfig::default())
    }

    /// Create a handler with explicit liveness configuration.
    ///
    /// This constructor is preferred in FEAGI runtime code paths where values
    /// come from centralized configuration (`feagi_configuration.toml`).
    pub fn new_with_liveness_config(
        agent_auth_backend: Box<dyn AgentAuth>,
        liveness_config: AgentLivenessConfig,
    ) -> FeagiAgentHandler {
        FeagiAgentHandler {
            agent_auth_backend,
            available_publishers: Vec::new(),
            available_pullers: Vec::new(),

            command_control_servers: Vec::new(),
            all_registered_agents: HashMap::new(),
            agent_mapping_to_command_control_server_index: HashMap::new(),
            last_inbound_activity_by_agent: HashMap::new(),
            last_command_control_activity_by_agent: HashMap::new(),
            sensors: Default::default(),
            motors: Default::default(),
            visualizations: Default::default(),
            sensor_poll_cursor: 0,
            liveness_config,
            last_stale_check_at: Instant::now(),

            device_registrations_by_descriptor: HashMap::new(),
            agent_id_by_descriptor: HashMap::new(),
            agent_identity_by_session: HashMap::new(),
            device_registrations_by_identity: HashMap::new(),
            session_id_by_identity: HashMap::new(),
            device_registrations_by_agent: HashMap::new(),
            pending_agent_configurations: Vec::new(),
            session_gates: HashMap::new(),
            declared_registrations_by_agent: HashMap::new(),
            declared_registrations_by_identity: HashMap::new(),
            assignment_state: HashMap::new(),
            accepted_sent_digest: HashMap::new(),
            legacy_path_logged: HashSet::new(),
            session_protocol_features: HashMap::new(),
        }
    }

    //region Get Properties

    pub fn get_all_registered_agents(
        &self,
    ) -> &HashMap<AgentID, (AgentDescriptor, Vec<AgentCapabilities>)> {
        &self.all_registered_agents
    }

    /// Liveness configuration this handler prunes against.
    pub fn get_liveness_config(&self) -> &AgentLivenessConfig {
        &self.liveness_config
    }

    /// Snapshot how long each registered agent has been quiet.
    ///
    /// Registration alone does not keep an agent alive: [`Self::try_prune_stale_agents`]
    /// removes any agent whose `last_activity_age` exceeds
    /// [`AgentLivenessConfig::heartbeat_timeout`], and that teardown drops the agent's
    /// motor/visualization publishers, closing its sockets. Exposing the ages lets
    /// callers see an agent approaching that threshold instead of only observing the
    /// disconnect after the fact.
    ///
    /// Records are ordered by base64 agent id so repeated calls are deterministic.
    pub fn get_agent_liveness(&self) -> Vec<AgentLivenessRecord> {
        let now = Instant::now();
        let mut records: Vec<AgentLivenessRecord> = self
            .all_registered_agents
            .iter()
            .map(
                |(agent_id, (descriptor, capabilities))| AgentLivenessRecord {
                    agent_id: *agent_id,
                    descriptor: descriptor.clone(),
                    capabilities: capabilities.clone(),
                    last_activity_age: self
                        .last_inbound_activity_by_agent
                        .get(agent_id)
                        .map(|seen| now.saturating_duration_since(*seen)),
                    last_command_control_age: self
                        .last_command_control_activity_by_agent
                        .get(agent_id)
                        .map(|seen| now.saturating_duration_since(*seen)),
                },
            )
            .collect();
        records.sort_by_key(|record| record.agent_id.to_base64());
        records
    }

    pub fn get_all_registered_sensors(&self) -> HashSet<AgentID> {
        self.sensors.keys().cloned().collect()
    }

    pub fn get_all_registered_motors(&self) -> HashSet<AgentID> {
        self.motors.keys().cloned().collect()
    }

    pub fn get_all_registered_visualizations(&self) -> HashSet<AgentID> {
        self.visualizations.keys().cloned().collect()
    }

    /// Register a logical agent entry without transport allocation.
    ///
    /// This utility is intended for deterministic transition/integration tests
    /// that need an active agent session record without starting network servers.
    pub fn register_logical_agent(
        &mut self,
        agent_id: AgentID,
        descriptor: AgentDescriptor,
        capabilities: Vec<AgentCapabilities>,
    ) {
        let key = AgentIdentityKey::LegacyDescriptor(descriptor.clone());
        self.register_logical_agent_with_identity(agent_id, descriptor, capabilities, key);
    }

    /// Drop a logical session as a deregistration does (for tests).
    pub fn deregister_logical_agent(&mut self, agent_id: AgentID) {
        self.deregister_agent_internal(agent_id, "logical deregistration");
    }

    /// Like [`Self::register_logical_agent`] with an explicit identity (for tests).
    pub fn register_logical_agent_with_identity(
        &mut self,
        agent_id: AgentID,
        descriptor: AgentDescriptor,
        capabilities: Vec<AgentCapabilities>,
        identity: AgentIdentityKey,
    ) {
        self.agent_identity_by_session.insert(agent_id, identity);
        self.all_registered_agents
            .insert(agent_id, (descriptor, capabilities));
        let now = Instant::now();
        self.last_inbound_activity_by_agent.insert(agent_id, now);
        self.last_command_control_activity_by_agent
            .insert(agent_id, now);
    }

    /// Forcefully deregister all currently connected agents.
    ///
    /// Returns the removed session IDs (base64) so callers can clear any
    /// runtime subscriptions keyed by session.
    pub fn force_deregister_all_agents(&mut self, reason: &str) -> Vec<String> {
        let ids: Vec<AgentID> = self.all_registered_agents.keys().copied().collect();
        let mut removed_ids = Vec::with_capacity(ids.len());
        for agent_id in ids {
            removed_ids.push(agent_id.to_base64());
            self.deregister_agent_internal(agent_id, reason);
        }
        removed_ids
    }

    pub fn get_command_control_server_info(&self) -> Vec<Box<dyn FeagiServerRouterProperties>> {
        let mut output: Vec<Box<dyn FeagiServerRouterProperties>> = Vec::new();
        for command_control_server in &self.command_control_servers {
            output.push(command_control_server.get_running_server_properties())
        }
        output
    }

    //region  REST

    /// Get device registrations by AgentID
    pub fn get_device_registrations_by_agent(
        &self,
        agent_id: AgentID,
    ) -> Option<&serde_json::Value> {
        self.device_registrations_by_agent.get(&agent_id)
    }

    /// Store device registrations by AgentDescriptor (REST API - before connection)
    /// Also stores the original agent_id for later WebSocket→REST bridging
    pub fn set_device_registrations_by_descriptor(
        &mut self,
        agent_id_base64: String,
        agent_descriptor: AgentDescriptor,
        device_registrations: serde_json::Value,
    ) {
        let key = AgentIdentityKey::LegacyDescriptor(agent_descriptor.clone());
        self.device_registrations_by_identity
            .insert(key.clone(), device_registrations.clone());
        self.session_id_by_identity
            .insert(key, agent_id_base64.clone());
        self.device_registrations_by_descriptor
            .insert(agent_descriptor.clone(), device_registrations);
        self.agent_id_by_descriptor
            .insert(agent_descriptor, agent_id_base64);
    }

    /// Store device registrations for a connected session under its identity key.
    fn store_device_registrations_for_session(
        &mut self,
        agent_id: AgentID,
        device_registrations: serde_json::Value,
    ) {
        let Some(key) = self.agent_identity_by_session.get(&agent_id).cloned() else {
            return;
        };
        match &key {
            AgentIdentityKey::LegacyDescriptor(descriptor) => {
                self.set_device_registrations_by_descriptor(
                    agent_id.to_base64(),
                    descriptor.clone(),
                    device_registrations,
                );
            }
            AgentIdentityKey::Uuid(_) => {
                self.declared_registrations_by_identity
                    .insert(key.clone(), device_registrations.clone());
                self.device_registrations_by_identity
                    .insert(key.clone(), device_registrations);
                self.session_id_by_identity
                    .insert(key, agent_id.to_base64());
            }
        }
    }

    /// Device registrations stored for an identity (works for UUID and legacy agents).
    pub fn get_device_registrations_by_identity(
        &self,
        identity: &AgentIdentityKey,
    ) -> Option<&serde_json::Value> {
        self.device_registrations_by_identity.get(identity)
    }

    /// Identity-scoped registration store (survives session teardown).
    pub fn get_device_registrations_by_identity_store(
        &self,
    ) -> &HashMap<AgentIdentityKey, serde_json::Value> {
        &self.device_registrations_by_identity
    }

    /// Last session id bound to each identity (survives session teardown).
    pub fn get_identity_session_ids(&self) -> &HashMap<AgentIdentityKey, String> {
        &self.session_id_by_identity
    }

    /// Identity key of a connected session.
    pub fn identity_for_session(&self, agent_id: AgentID) -> Option<&AgentIdentityKey> {
        self.agent_identity_by_session.get(&agent_id)
    }

    /// Permanent UUID the session registered with; `None` for legacy sessions and unknown ids.
    pub fn agent_uuid_for_session(&self, agent_id: AgentID) -> Option<Uuid> {
        self.agent_identity_by_session
            .get(&agent_id)
            .and_then(AgentIdentityKey::uuid)
    }

    /// Device registrations to use for a connected session: the identity-keyed store first,
    /// the legacy descriptor store second, the per-session copy last.
    pub fn device_registrations_for_session(
        &self,
        agent_id: AgentID,
    ) -> Option<&serde_json::Value> {
        let by_identity = self
            .agent_identity_by_session
            .get(&agent_id)
            .and_then(|identity| self.device_registrations_by_identity.get(identity));
        by_identity
            .or_else(|| {
                let (descriptor, _) = self.all_registered_agents.get(&agent_id)?;
                self.device_registrations_by_descriptor.get(descriptor)
            })
            .or_else(|| self.device_registrations_by_agent.get(&agent_id))
    }

    /// Get device registrations by AgentDescriptor (REST API queries)
    pub fn get_device_registrations_by_descriptor(
        &self,
        agent_descriptor: &AgentDescriptor,
    ) -> Option<&serde_json::Value> {
        self.device_registrations_by_descriptor
            .get(agent_descriptor)
    }

    /// Descriptor-scoped registration map used by auto-create after reconnect.
    pub fn get_device_registrations_by_descriptor_store(
        &self,
    ) -> &HashMap<AgentDescriptor, serde_json::Value> {
        &self.device_registrations_by_descriptor
    }

    /// Session-scoped registration map for currently connected agents.
    pub fn get_device_registrations_by_agent_store(&self) -> &HashMap<AgentID, serde_json::Value> {
        &self.device_registrations_by_agent
    }

    /// Last session id bound to each descriptor (survives session teardown).
    pub fn get_descriptor_session_ids(&self) -> &HashMap<AgentDescriptor, String> {
        &self.agent_id_by_descriptor
    }

    /// Store device registrations by AgentID (active connection)
    pub fn set_device_registrations_by_agent(
        &mut self,
        agent_id: AgentID,
        device_registrations: serde_json::Value,
    ) {
        self.declared_registrations_by_agent
            .insert(agent_id, device_registrations.clone());
        self.device_registrations_by_agent
            .insert(agent_id, device_registrations);
    }

    /// Remember what the session declared (local unit indexes), per session and per UUID identity.
    fn record_declared_registrations(
        &mut self,
        agent_id: AgentID,
        device_registrations: serde_json::Value,
    ) {
        if let Some(identity @ AgentIdentityKey::Uuid(_)) =
            self.agent_identity_by_session.get(&agent_id).cloned()
        {
            self.declared_registrations_by_identity
                .insert(identity, device_registrations.clone());
        }
        self.declared_registrations_by_agent
            .insert(agent_id, device_registrations);
    }

    /// The registration the session declared (local unit indexes): the input for the index
    /// allocator on every reconcile (reconnect, genome reload). `device_registrations_for_session`
    /// and the other getters return the ASSIGNED view once a feature-declaring session is
    /// reconciled. For a legacy identity this is the same blob as `device_registrations_for_session`.
    pub fn declared_registrations_for_session(
        &self,
        agent_id: AgentID,
    ) -> Option<&serde_json::Value> {
        match self.agent_identity_by_session.get(&agent_id) {
            Some(identity @ AgentIdentityKey::Uuid(_)) => self
                .declared_registrations_by_identity
                .get(identity)
                .or_else(|| self.declared_registrations_by_agent.get(&agent_id))
                .or_else(|| self.device_registrations_for_session(agent_id)),
            _ => self.device_registrations_for_session(agent_id),
        }
    }

    /// Identity to reconcile a session's registrations under.
    ///
    /// A session that sent a UUID but did NOT declare `io_index_assignment` cannot adopt
    /// assigned indexes, so it is reconciled as a legacy agent (no plate, never given another
    /// agent's areas). Logged once per session. Every reconcile call site uses this.
    pub fn reconcile_identity_for_session(
        &mut self,
        agent_id: AgentID,
    ) -> Option<AgentIdentityKey> {
        let identity = self.agent_identity_by_session.get(&agent_id)?.clone();
        if matches!(identity, AgentIdentityKey::Uuid(_))
            && !self.session_supports(agent_id, RegistrationRequest::IO_INDEX_ASSIGNMENT)
        {
            if self.legacy_path_logged.insert(agent_id) {
                info!(
                    target: "feagi-agent",
                    "Session {} has a permanent id but did not declare io_index_assignment: its IO areas are handled as a legacy agent's (no IO plate)",
                    agent_id.to_base64()
                );
            }
            if let Some((descriptor, _)) = self.all_registered_agents.get(&agent_id) {
                return Some(AgentIdentityKey::LegacyDescriptor(descriptor.clone()));
            }
        }
        Some(identity)
    }

    /// Declare the protocol features of a session (registration does this on the wire; this is
    /// for deterministic tests that register logical sessions).
    pub fn set_session_protocol_features(&mut self, agent_id: AgentID, features: Vec<String>) {
        self.session_protocol_features.insert(agent_id, features);
    }

    /// Drain and return queued AgentConfiguration payloads received from agents.
    ///
    /// FEAGI runtime can use this to perform deterministic follow-up processing
    /// immediately after command/control ingestion.
    /// Mark a session refused. Returns `true` when this is a new refusal (or a changed one), so
    /// the caller logs once rather than per packet. A refusal also lets the next accepted
    /// configuration be sent again.
    pub fn mark_session_refused(
        &mut self,
        agent_id: AgentID,
        summary: SessionRefusalSummary,
    ) -> bool {
        self.accepted_sent_digest.remove(&agent_id);
        self.session_gates
            .insert(agent_id, SessionGateReason::Refused(summary.clone()))
            != Some(SessionGateReason::Refused(summary))
    }

    /// Clear a refusal after a later accepted configuration. Returns whether it was set. Does
    /// not touch an assignment gate.
    pub fn clear_session_refused(&mut self, agent_id: AgentID) -> bool {
        if matches!(
            self.session_gates.get(&agent_id),
            Some(SessionGateReason::Refused(_))
        ) {
            self.session_gates.remove(&agent_id);
            true
        } else {
            false
        }
    }

    /// Whether the session's last device configuration was refused.
    pub fn is_session_refused(&self, agent_id: AgentID) -> bool {
        matches!(
            self.session_gates.get(&agent_id),
            Some(SessionGateReason::Refused(_))
        )
    }

    /// Why the session was refused, if it is.
    pub fn session_refusal(&self, agent_id: AgentID) -> Option<&SessionRefusalSummary> {
        match self.session_gates.get(&agent_id) {
            Some(SessionGateReason::Refused(summary)) => Some(summary),
            _ => None,
        }
    }

    /// Whether the session's data is held back (refused, or awaiting the assignment ack).
    pub fn is_session_gated(&self, agent_id: AgentID) -> bool {
        self.session_gates.contains_key(&agent_id)
    }

    /// Why the session's data is held back, if it is.
    pub fn session_gate(&self, agent_id: AgentID) -> Option<&SessionGateReason> {
        self.session_gates.get(&agent_id)
    }

    /// Ids of all gated sessions: their sensory frames are dropped and they get no motor
    /// subscription.
    pub fn gated_session_ids(&self) -> HashSet<AgentID> {
        self.session_gates.keys().copied().collect()
    }

    /// Set or clear the gate of a session. One log line per change. Returns whether it changed.
    fn set_session_gate(&mut self, agent_id: AgentID, gate: Option<SessionGateReason>) -> bool {
        let previous = self.session_gates.get(&agent_id);
        if previous == gate.as_ref() {
            return false;
        }
        match &gate {
            Some(SessionGateReason::AwaitingAssignmentAck { digest }) => info!(
                target: "feagi-agent",
                "Session {} is gated until it confirms its IO index assignments (digest {}); its sensory data is dropped and it has no motor subscription meanwhile",
                agent_id.to_base64(),
                digest
            ),
            Some(SessionGateReason::Refused(_)) => {}
            None => info!(
                target: "feagi-agent",
                "Session {} is no longer gated",
                agent_id.to_base64()
            ),
        }
        match gate {
            Some(gate) => self.session_gates.insert(agent_id, gate),
            None => self.session_gates.remove(&agent_id),
        };
        true
    }

    /// Record an accepted reconcile of a session. For a session that declared
    /// `io_index_assignment`: the stored registrations (session and identity) are rewritten to
    /// `assigned_registrations` (assigned unit indexes), and the session is gated until the
    /// agent confirms the assignments when any assigned index differs from the declared one.
    /// A session that did not declare it is untouched, only an earlier refusal is cleared.
    /// Returns the assignment digest (`None` for such a session).
    pub fn record_reconcile_success(
        &mut self,
        agent_id: AgentID,
        assigned_registrations: serde_json::Value,
        assignments: &[IoIndexAssignment],
    ) -> Option<String> {
        if !self.session_supports(agent_id, RegistrationRequest::IO_INDEX_ASSIGNMENT) {
            self.clear_session_refused(agent_id);
            return None;
        }
        if let Some(identity @ AgentIdentityKey::Uuid(_)) =
            self.agent_identity_by_session.get(&agent_id).cloned()
        {
            self.device_registrations_by_identity
                .insert(identity, assigned_registrations.clone());
        }
        self.device_registrations_by_agent
            .insert(agent_id, assigned_registrations);
        let digest = assignment_digest(assignments);
        let differs = assignments
            .iter()
            .any(|a| a.local_index != a.assigned_index);
        let state =
            self.assignment_state
                .entry(agent_id)
                .or_insert_with(|| SessionAssignmentState {
                    digest: digest.clone(),
                    acked: false,
                });
        if state.digest != digest {
            // A different assignment set needs its own confirmation.
            *state = SessionAssignmentState {
                digest: digest.clone(),
                acked: false,
            };
        }
        let gate = (differs && !state.acked).then(|| SessionGateReason::AwaitingAssignmentAck {
            digest: digest.clone(),
        });
        self.set_session_gate(agent_id, gate);
        Some(digest)
    }

    /// The agent says it applied the assignments with `digest`. A matching digest clears the
    /// assignment gate; a wrong one keeps the session gated and logs. Returns whether it matched.
    fn handle_assignments_applied(&mut self, agent_id: AgentID, digest: &str) -> bool {
        let matches = match self.assignment_state.get_mut(&agent_id) {
            Some(state) if state.digest == digest => {
                state.acked = true;
                true
            }
            Some(state) => {
                warn!(
                    target: "feagi-agent",
                    "Session {} confirmed assignments with digest {} but the current ones have digest {}; it stays gated",
                    agent_id.to_base64(),
                    digest,
                    state.digest
                );
                false
            }
            None => {
                warn!(
                    target: "feagi-agent",
                    "Session {} confirmed assignments (digest {}) but none were applied to it",
                    agent_id.to_base64(),
                    digest
                );
                false
            }
        };
        if matches
            && matches!(
                self.session_gates.get(&agent_id),
                Some(SessionGateReason::AwaitingAssignmentAck { .. })
            )
        {
            self.set_session_gate(agent_id, None);
        }
        matches
    }

    /// Whether a `ConfigurationAccepted` with this digest still has to be sent to the session
    /// (once per distinct digest; again after the agent re-sent its configuration or a refusal).
    fn accepted_needs_sending(&self, agent_id: AgentID, digest: &str) -> bool {
        self.accepted_sent_digest.get(&agent_id).map(String::as_str) != Some(digest)
    }

    /// Whether the session declared `feature` (see `RegistrationRequest::protocol_features`).
    pub fn session_supports(&self, agent_id: AgentID, feature: &str) -> bool {
        self.session_protocol_features
            .get(&agent_id)
            .is_some_and(|features| features.iter().any(|f| f == feature))
    }

    /// Send an unsolicited `AgentConfiguration` result (`ConfigurationAccepted` /
    /// `ConfigurationRefused`) to the session, only when it declared
    /// `RegistrationRequest::IO_INDEX_ASSIGNMENT`. Returns whether it was sent; a session
    /// that did not declare the feature gets nothing (an older client cannot decode it).
    pub fn send_configuration_result_to_agent(
        &mut self,
        agent_id: AgentID,
        message: FeagiMessage,
    ) -> Result<bool, FeagiAgentError> {
        if !self.session_supports(agent_id, RegistrationRequest::IO_INDEX_ASSIGNMENT) {
            return Ok(false);
        }
        let sent_digest = match &message {
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::ConfigurationAccepted {
                    assignment_digest,
                    ..
                },
            ) => {
                if !self.accepted_needs_sending(agent_id, assignment_digest) {
                    return Ok(false);
                }
                Some(assignment_digest.clone())
            }
            _ => None,
        };
        self.send_message_to_agent(agent_id, message, 0)?;
        if let Some(digest) = sent_digest {
            self.accepted_sent_digest.insert(agent_id, digest);
        }
        Ok(true)
    }

    pub fn drain_pending_agent_configurations(&mut self) -> Vec<(AgentID, serde_json::Value)> {
        std::mem::take(&mut self.pending_agent_configurations)
    }

    // TODO redudant, you can simply check if a AgentID has the capability hash?
    /// Check if a agent has visualization capability configured
    /// Returns (agent_id_base64, rate_hz) for registration with RuntimeService
    pub fn get_visualization_info_for_agent(&self, agent_id: AgentID) -> Option<(String, f64)> {
        let device_regs = self.device_registrations_by_agent.get(&agent_id)?;
        let viz = device_regs.get("visualization")?;
        let rate_hz = viz.get("rate_hz").and_then(|v| v.as_f64())?;

        if rate_hz > 0.0 {
            let key = self.agent_identity_by_session.get(&agent_id)?;
            let agent_id = self.session_id_by_identity.get(key)?.clone();
            Some((agent_id, rate_hz))
        } else {
            None
        }
    }

    //endregion

    //endregion

    //region Add Servers

    /// Add a poll-based command/control server (ZMQ/WS). The router is wrapped in a
    /// [`CommandControlWrapper`] that only exposes messages.
    pub fn add_and_start_command_control_server(
        &mut self,
        router_property: Box<dyn FeagiServerRouterProperties>,
    ) -> Result<(), FeagiAgentError> {
        let mut router = router_property.as_boxed_server_router();
        router.request_start()?;
        let translator = CommandControlWrapper::new(router);
        self.command_control_servers.push(translator);
        Ok(())
    }

    pub fn add_publisher_server(&mut self, publisher: Box<dyn FeagiServerPublisherProperties>) {
        // TODO check for collisions
        self.available_publishers.push(publisher);
    }

    pub fn add_puller_server(&mut self, puller: Box<dyn FeagiServerPullerProperties>) {
        // TODO check for collisions
        self.available_pullers.push(puller);
    }

    // TODO talk about forcibly starting servers
    /*
    /// Add and start a broadcast publisher server (e.g., visualization on port 9050)
    /// This creates a running server instance that can be polled and broadcast to
    /// NOTE: This does NOT add to available_publishers - broadcast publishers are shared
    pub fn add_and_start_broadcast_publisher(&mut self, publisher_props: Box<dyn FeagiServerPublisherProperties>) -> Result<(), FeagiAgentError> {
        let mut publisher = publisher_props.as_boxed_server_publisher();
        publisher.request_start()?;
        self.broadcast_publishers.push(publisher);
        Ok(())
    }

     */

    //endregion

    //region Command and Control

    /// Poll all command and control servers. Messages for registration request and heartbeat are
    /// handled internally here. Others are raised for FEAGI to act upon
    pub fn poll_command_and_control(
        &mut self,
    ) -> Result<Option<(AgentID, FeagiMessage)>, FeagiAgentError> {
        self.try_prune_stale_agents();
        for (command_index, translator) in self.command_control_servers.iter_mut().enumerate() {
            // TODO smarter error handling. Many things don't deserve a panic
            let possible_message =
                translator.poll_for_incoming_messages(&self.all_registered_agents)?;

            match possible_message {
                None => {
                    continue;
                }
                Some((agent_id, message, is_new_agent)) => {
                    if is_new_agent {
                        return self.handle_messages_from_unknown_agent_ids(
                            agent_id,
                            &message,
                            command_index,
                        );
                    } else {
                        return self.handle_messages_from_known_agent_ids(agent_id, message);
                    }
                }
            }
        }
        // Nothing to report from anyone!
        Ok(None)
    }

    /// Send a command and control message to a specific agent
    pub fn send_message_to_agent(
        &mut self,
        agent_id: AgentID,
        message: FeagiMessage,
        increment_counter: u16,
    ) -> Result<(), FeagiAgentError> {
        let translator_index = match self
            .agent_mapping_to_command_control_server_index
            .get(&agent_id)
        {
            None => {
                return Err(FeagiAgentError::Other(
                    "No such Agent ID exists!".to_string(),
                ))
            }
            Some(index) => index,
        };

        let command_translator = match self.command_control_servers.get_mut(*translator_index) {
            None => {
                panic!("Missing Index for command control server!") // something went wrong
            }
            Some(translator) => translator,
        };
        command_translator.send_message(agent_id, message, increment_counter)
    }

    /// Send a command/control response via the router that received the request.
    ///
    /// This is used for unknown sessions (pre-registration), where agent-to-router
    /// mapping does not exist yet.
    fn send_message_via_command_server(
        &mut self,
        command_server_index: CommandServerIndex,
        session_id: AgentID,
        message: FeagiMessage,
        increment_counter: u16,
    ) -> Result<(), FeagiAgentError> {
        let command_translator = self
            .command_control_servers
            .get_mut(command_server_index)
            .ok_or_else(|| {
                FeagiAgentError::Other("Missing command control server index".to_string())
            })?;
        command_translator.send_message(session_id, message, increment_counter)
    }

    pub fn send_motor_data_to_agent(
        &mut self,
        agent_id: AgentID,
        data: &FeagiByteContainer,
    ) -> Result<(), FeagiAgentError> {
        let motor_translator = self
            .motors
            .get_mut(&agent_id)
            .ok_or_else(|| FeagiAgentError::Other("No Agent ID exists!".to_string()))?;
        motor_translator.poll_and_send_buffered_motor_data(data)?;
        Ok(())
    }

    pub fn send_visualization_data_to_agent(
        &mut self,
        agent_id: AgentID,
        data: &FeagiByteContainer,
    ) -> Result<(), FeagiAgentError> {
        let visualization_translator = self
            .visualizations
            .get_mut(&agent_id)
            .ok_or_else(|| FeagiAgentError::Other("No Agent ID exists!".to_string()))?;
        visualization_translator.poll_and_send_visualization_data(data)?;
        Ok(())
    }

    //endregion

    //region Agents

    /// Next round-robin slot. An empty map resets the cursor so a later
    /// registration does not index off the end of the new set.
    fn next_poll_cursor(index: usize, remaining: usize) -> usize {
        if remaining == 0 {
            0
        } else {
            (index + 1) % remaining
        }
    }

    /// Poll slots round-robin from `start`, stopping at the first slot that returns data.
    /// Slots after it are not polled, so their pending data stays unconsumed for the next
    /// round. Errors from slots polled before the delivering slot are collected.
    fn poll_round_robin<T>(
        count: usize,
        start: usize,
        mut poll: impl FnMut(usize) -> Result<Option<T>, String>,
    ) -> RoundResult<T> {
        let mut errored = Vec::new();
        for offset in 0..count {
            let idx = (start + offset) % count;
            match poll(idx) {
                Ok(Some(data)) => return (Some((idx, data)), errored),
                Ok(None) => {}
                Err(error) => errored.push((idx, error)),
            }
        }
        (None, errored)
    }

    /// Next sensory frame from an agent whose configuration was not refused. Frames of a
    /// refused session are consumed and dropped here, so they never reach the intake queue.
    pub fn poll_agent_sensors(&mut self) -> Result<Option<FeagiByteContainer>, FeagiAgentError> {
        let refused = self.session_gates.clone();
        let mut errors = Vec::new();
        // Poll lazily: only pull the next frame while the previous one was dropped.
        let result = first_frame_from_unrefused_session(&refused, 64, || {
            match self.poll_agent_sensors_once() {
                Ok(next) => next,
                Err(e) => {
                    errors.push(e);
                    None
                }
            }
        });
        if let Some(e) = errors.pop() {
            return Err(e);
        }
        Ok(result)
    }

    fn poll_agent_sensors_once(
        &mut self,
    ) -> Result<Option<(AgentID, FeagiByteContainer)>, FeagiAgentError> {
        let mut sensor_ids: Vec<AgentID> = self.sensors.keys().copied().collect();
        if sensor_ids.is_empty() {
            return Ok(None);
        }

        sensor_ids.sort_by_key(|agent_id| agent_id.to_base64());
        let count = sensor_ids.len();
        let start = self.sensor_poll_cursor % count;

        // Stop at the first agent that delivers: polling consumes that agent's pending
        // frame, so polling further agents would drop their frames. One agent's socket
        // error must not skip the rest of the round.
        let (delivered, errored_idx) = Self::poll_round_robin(count, start, |idx| {
            let agent_id = sensor_ids[idx];
            let Some(translator) = self.sensors.get_mut(&agent_id) else {
                return Ok(None);
            };
            match translator.poll_sensor_server() {
                Ok(Some(data)) => Ok(Some(data.clone())),
                Ok(None) => Ok(None),
                Err(error) => Err(error.to_string()),
            }
        });
        let errored: Vec<(AgentID, String)> = errored_idx
            .into_iter()
            .map(|(idx, error)| (sensor_ids[idx], error))
            .collect();

        for (agent_id, error) in &errored {
            let reason = format!("sensor socket error: {error}");
            self.deregister_agent_internal(*agent_id, &reason);
        }

        if let Some((idx, data)) = delivered {
            let agent_id = sensor_ids[idx];
            if self.sensors.contains_key(&agent_id) {
                self.refresh_inbound_activity(agent_id);
            }
            self.sensor_poll_cursor = Self::next_poll_cursor(idx, self.sensors.len());
            return Ok(Some((agent_id, data)));
        }

        self.sensor_poll_cursor = Self::next_poll_cursor(start, self.sensors.len());
        Ok(None)
    }

    pub fn poll_agent_motors(&mut self) -> Result<(), FeagiAgentError> {
        let motor_ids: Vec<AgentID> = self.motors.keys().copied().collect();
        let mut errored: Vec<(AgentID, String)> = Vec::new();
        for agent_id in motor_ids {
            if let Some(translator) = self.motors.get_mut(&agent_id) {
                if let Err(error) = translator.poll_motor_server() {
                    errored.push((agent_id, error.to_string()));
                }
            }
        }
        for (agent_id, error) in &errored {
            let reason = format!("motor socket error: {error}");
            self.deregister_agent_internal(*agent_id, &reason);
        }
        Ok(())
    }

    pub fn poll_agent_visualizers(&mut self) -> Result<(), FeagiAgentError> {
        let visualizer_ids: Vec<AgentID> = self.visualizations.keys().copied().collect();
        let mut errored: Vec<(AgentID, String)> = Vec::new();
        for agent_id in visualizer_ids {
            if let Some(translator) = self.visualizations.get_mut(&agent_id) {
                if let Err(error) = translator.poll_visualization_server() {
                    errored.push((agent_id, error.to_string()));
                }
            }
        }
        for (agent_id, error) in &errored {
            let reason = format!("visualization socket error: {error}");
            self.deregister_agent_internal(*agent_id, &reason);
        }
        Ok(())
    }

    pub fn send_motor_data(
        &mut self,
        agent_id: AgentID,
        motor_data: &FeagiByteContainer,
    ) -> Result<(), FeagiAgentError> {
        let embodiment_option = self.motors.get_mut(&agent_id);
        match embodiment_option {
            Some(embodiment) => {
                embodiment.poll_and_send_buffered_motor_data(motor_data)?;
                Ok(())
            }
            None => Err(FeagiAgentError::UnableToSendData(
                "Nonexistant Agent ID!".to_string(),
            )),
        }
    }

    /// Send visualization data to a specific agent via dedicated visualization channel
    pub fn send_visualization_data(
        &mut self,
        agent_id: AgentID,
        viz_data: &FeagiByteContainer,
    ) -> Result<(), FeagiAgentError> {
        let embodiment_option = self.visualizations.get_mut(&agent_id);
        match embodiment_option {
            Some(embodiment) => {
                embodiment.poll_and_send_visualization_data(viz_data)?;
                Ok(())
            }
            None => Err(FeagiAgentError::UnableToSendData(
                "Nonexistant Agent ID!".to_string(),
            )),
        }
    }

    //endregion

    //region Internal

    //region Get property

    fn try_get_puller_property_index(
        &mut self,
        wanted_protocol: &TransportProtocolImplementation,
    ) -> Result<usize, FeagiAgentError> {
        for i in 0..self.available_pullers.len() {
            let available_puller = &self.available_pullers[i];
            if &available_puller
                .get_bind_point()
                .as_transport_protocol_implementation()
                != wanted_protocol
            {
                // not the protocol we are looking for
                continue;
            } else {
                // found the protocol we want
                return Ok(i);
            }
        }
        Err(FeagiAgentError::InitFail(
            "Missing required protocol puller".to_string(),
        ))
    }

    fn try_get_publisher_property_index(
        &mut self,
        wanted_protocol: &TransportProtocolImplementation,
    ) -> Result<usize, FeagiAgentError> {
        for i in 0..self.available_publishers.len() {
            let available_publisher = &self.available_publishers[i];
            if &available_publisher.get_protocol() != wanted_protocol {
                // not the protocol we are looking for
                continue;
            } else {
                // found the protocol we want
                return Ok(i);
            }
        }
        Err(FeagiAgentError::InitFail(
            "Missing required protocol publisher".to_string(),
        ))
    }

    fn try_get_last_publisher_property_index(
        &mut self,
        wanted_protocol: &TransportProtocolImplementation,
    ) -> Result<usize, FeagiAgentError> {
        for i in (0..self.available_publishers.len()).rev() {
            let available_publisher = &self.available_publishers[i];
            if &available_publisher.get_protocol() != wanted_protocol {
                continue;
            } else {
                return Ok(i);
            }
        }
        Err(FeagiAgentError::InitFail(
            "Missing required protocol publisher".to_string(),
        ))
    }

    //endregion

    //region Message Handling

    fn handle_messages_from_unknown_agent_ids(
        &mut self,
        agent_id: AgentID,
        message: &FeagiMessage,
        command_control_index: CommandServerIndex,
    ) -> Result<Option<(AgentID, FeagiMessage)>, FeagiAgentError> {
        match &message {
            FeagiMessage::AgentRegistration(register_message) => {
                match &register_message {
                    AgentRegistrationMessage::ClientRequestRegistration(registration_request) => {
                        debug!(
                            target: "feagi-agent",
                            "WS registration request received: session={} descriptor={:?} caps={:?} protocol={:?}",
                            agent_id.to_base64(),
                            registration_request.agent_descriptor(),
                            registration_request.requested_capabilities(),
                            registration_request.connection_protocol()
                        );
                        let auth_result = self
                            .agent_auth_backend
                            .verify_agent_allowed_to_connect(registration_request);
                        if auth_result.is_err() {
                            warn!(
                                target: "feagi-agent",
                                "WS registration rejected by auth backend: session={} descriptor={:?}",
                                agent_id.to_base64(),
                                registration_request.agent_descriptor()
                            );
                            self.send_message_via_command_server(
                                command_control_index,
                                agent_id,
                                FeagiMessage::AgentRegistration(
                                    AgentRegistrationMessage::ServerRespondsRegistration(
                                        RegistrationResponse::FailedInvalidAuth,
                                    ),
                                ),
                                0,
                            )?;
                            return Ok(None);
                        }
                        let identity = match AgentIdentityKey::from_request(registration_request) {
                            Ok(identity) => identity,
                            Err(err) => {
                                warn!(
                                    target: "feagi-agent",
                                    "WS registration refused (invalid agent uuid): session={} error={}",
                                    agent_id.to_base64(),
                                    err
                                );
                                self.send_message_via_command_server(
                                    command_control_index,
                                    agent_id,
                                    FeagiMessage::AgentRegistration(
                                        AgentRegistrationMessage::ServerRespondsRegistration(
                                            RegistrationResponse::FailedInvalidRequest,
                                        ),
                                    ),
                                    0,
                                )?;
                                return Ok(None);
                            }
                        };
                        if identity.uuid().is_none() {
                            warn!(
                                target: "feagi-agent",
                                "legacy registration: agent sent no permanent id and should be updated: session={} descriptor={:?}",
                                agent_id.to_base64(),
                                registration_request.agent_descriptor()
                            );
                        }
                        // auth passed; if the same identity is already connected, replace it
                        // before this registration so the new session always gets a reply
                        // and the sensor endpoint that goes with it. A fresh heartbeat on
                        // the old session must not keep that session (and a dead sensor
                        // socket) registered.
                        if let Some(existing_agent_id) = self.find_agent_id_by_identity(&identity) {
                            let replacement_reason = format!(
                                "replaced by registration session={}",
                                agent_id.to_base64()
                            );
                            self.deregister_agent_internal(existing_agent_id, &replacement_reason);
                        }

                        // register and always respond deterministically (avoid client timeouts).
                        let mappings = match self.register_agent(
                            agent_id,
                            *registration_request.connection_protocol(),
                            registration_request.requested_capabilities().to_vec(),
                            registration_request.agent_descriptor().clone(),
                            identity,
                            command_control_index,
                        ) {
                            Ok(mappings) => mappings,
                            Err(_) => {
                                error!(
                                    target: "feagi-agent",
                                    "WS registration failed while creating transport mappings: session={} descriptor={:?}",
                                    agent_id.to_base64(),
                                    registration_request.agent_descriptor()
                                );
                                self.send_message_via_command_server(
                                    command_control_index,
                                    agent_id,
                                    FeagiMessage::AgentRegistration(
                                        AgentRegistrationMessage::ServerRespondsRegistration(
                                            RegistrationResponse::FailedInvalidRequest,
                                        ),
                                    ),
                                    0,
                                )?;
                                return Ok(None);
                            }
                        };

                        self.session_protocol_features
                            .insert(agent_id, registration_request.protocol_features().to_vec());
                        let mapped_caps: Vec<_> = mappings.keys().cloned().collect();
                        let sensor_endpoint = mappings.get(&AgentCapabilities::SendSensorData);
                        info!(
                            target: "feagi-agent",
                            "registration accepted: session={} sensor_endpoint={:?}",
                            agent_id.to_base64(),
                            sensor_endpoint
                        );
                        let response = RegistrationResponse::Success(agent_id, mappings);
                        let response_message = FeagiMessage::AgentRegistration(
                            AgentRegistrationMessage::ServerRespondsRegistration(response),
                        );
                        self.send_message_via_command_server(
                            command_control_index,
                            agent_id,
                            response_message,
                            0,
                        )?;
                        debug!(
                            target: "feagi-agent",
                            "WS registration success response sent: session={} descriptor={:?} mapped_caps={:?}",
                            agent_id.to_base64(),
                            registration_request.agent_descriptor(),
                            mapped_caps
                        );
                        Ok(None)
                    }
                    AgentRegistrationMessage::ClientRequestDeregistration(_) => {
                        let response = FeagiMessage::AgentRegistration(
                            AgentRegistrationMessage::ServerRespondsDeregistration(
                                DeregistrationResponse::NotRegistered,
                            ),
                        );
                        self.send_message_via_command_server(
                            command_control_index,
                            agent_id,
                            response,
                            0,
                        )?;
                        Ok(None)
                    }
                    _ => {
                        // If not requesting registration, we dont want to hear it
                        Ok(None)
                    }
                }
            }
            FeagiMessage::HeartBeat => {
                // A heartbeat from a session FEAGI does not know (for example after a genome
                // upload force-deregistered every agent) is answered with NotRegistered, so
                // the client learns it must register again instead of waiting forever.
                self.send_message_via_command_server(
                    command_control_index,
                    agent_id,
                    FeagiMessage::AgentRegistration(
                        AgentRegistrationMessage::ServerRespondsDeregistration(
                            DeregistrationResponse::NotRegistered,
                        ),
                    ),
                    0,
                )?;
                Ok(None)
            }
            _ => {
                // If the new agent is not registering, we don't want to hear it
                Ok(None)
            }
        }
    }

    fn handle_messages_from_known_agent_ids(
        &mut self,
        agent_id: AgentID,
        message: FeagiMessage,
    ) -> Result<Option<(AgentID, FeagiMessage)>, FeagiAgentError> {
        self.refresh_inbound_activity(agent_id);
        self.refresh_command_control_activity(agent_id);
        match &message {
            FeagiMessage::AgentRegistration(register_message) => {
                match register_message {
                    AgentRegistrationMessage::ClientRequestDeregistration(request) => {
                        // Respond first so REQ/REP clients can complete the in-flight request.
                        self.send_message_to_agent(
                            agent_id,
                            FeagiMessage::AgentRegistration(
                                AgentRegistrationMessage::ServerRespondsDeregistration(
                                    DeregistrationResponse::Success,
                                ),
                            ),
                            0,
                        )?;
                        let dereg_reason = request
                            .reason()
                            .map(|text| format!("client request: {}", text))
                            .unwrap_or_else(|| "client request".to_string());
                        self.deregister_agent_internal(agent_id, &dereg_reason);
                        Ok(None)
                    }
                    AgentRegistrationMessage::ClientRequestRegistration(_) => {
                        // Same socket, already known. Replace through the registration
                        // path so the client always gets Success or a failure, not silence.
                        let command_control_index = self
                            .agent_mapping_to_command_control_server_index
                            .get(&agent_id)
                            .copied()
                            .ok_or_else(|| {
                                FeagiAgentError::Other(
                                    "No command server index for registered agent".to_string(),
                                )
                            })?;
                        self.handle_messages_from_unknown_agent_ids(
                            agent_id,
                            &message,
                            command_control_index,
                        )
                    }
                    _ => {
                        // Server-originated registration messages are not requests.
                        Ok(None)
                    }
                }
            }
            FeagiMessage::HeartBeat => {
                // We can handle heartbeat here
                // TODO or maybe we should let the higher levels handle it?
                self.send_message_to_agent(agent_id, FeagiMessage::HeartBeat, 0)?;
                Ok(None)
            }
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::AgentConfigurationDetails(device_def),
            ) => {
                let device_regs = serde_json::to_value(device_def).unwrap_or_else(|_| {
                    tracing::warn!(
                        target: "feagi-agent",
                        "Failed to serialize AgentConfigurationDetails to JSON"
                    );
                    serde_json::Value::Object(serde_json::Map::new())
                });
                // The agent sent its configuration again: tell it the result again.
                self.accepted_sent_digest.remove(&agent_id);
                self.record_declared_registrations(agent_id, device_regs.clone());
                // Once assignments exist the stored (assigned) view stays until the reconcile
                // that follows rewrites it; overwriting it with the local indexes would let
                // routing see another agent's ids in between.
                if !self.assignment_state.contains_key(&agent_id) {
                    self.set_device_registrations_by_agent(agent_id, device_regs.clone());
                    self.store_device_registrations_for_session(agent_id, device_regs.clone());
                }
                self.pending_agent_configurations
                    .push((agent_id, device_regs.clone()));
                debug!(
                    target: "feagi-agent",
                    "Stored device registrations for agent {}",
                    agent_id.to_base64()
                );
                // Reply on this request immediately. Holding the reply until
                // auto_create finishes leaves the control socket unanswered; a
                // later stop/deregister on that socket terminates FEAGI.
                self.send_message_to_agent(agent_id, FeagiMessage::HeartBeat, 0)?;
                Ok(None)
            }
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::AssignmentsApplied { assignment_digest },
            ) => {
                self.handle_assignments_applied(agent_id, assignment_digest);
                self.send_message_to_agent(agent_id, FeagiMessage::HeartBeat, 0)?;
                Ok(None)
            }
            _ => {
                // Throw up anything else
                Ok(Some((agent_id, message)))
            }
        }
    }

    //endregion

    //region Registration

    fn register_agent(
        &mut self,
        agent_id: AgentID,
        wanted_protocol: TransportProtocolImplementation,
        agent_capabilities: Vec<AgentCapabilities>,
        descriptor: AgentDescriptor,
        identity: AgentIdentityKey,
        command_server_index: CommandServerIndex,
    ) -> Result<HashMap<AgentCapabilities, TransportProtocolEndpoint>, FeagiAgentError> {
        // TODO prevent duplicate registration
        /*
        if self.all_registered_agents.contains_key(&agent_id) {
            return Err(FeagiAgentError::ConnectionFailed(
                "Agent Already registered".to_string(),
            ));
        }

         */

        let mut used_puller_indices: Vec<usize> = Vec::new();
        let mut used_publisher_indices: Vec<usize> = Vec::new();
        let mut sensor_servers: Vec<Box<dyn FeagiServerPuller>> = Vec::new();
        let mut motor_servers: Vec<Box<dyn FeagiServerPublisher>> = Vec::new();
        let mut visualizer_servers: Vec<Box<dyn FeagiServerPublisher>> = Vec::new();
        let mut endpoint_mappings: HashMap<AgentCapabilities, TransportProtocolEndpoint> =
            HashMap::new();

        // We try spawning all the servers first without taking any properties out mof circulation
        for agent_capability in &agent_capabilities {
            match agent_capability {
                AgentCapabilities::SendSensorData => {
                    let puller_property_index =
                        self.try_get_puller_property_index(&wanted_protocol)?;
                    let puller_property = &self.available_pullers[puller_property_index];
                    let mut sensor_server = puller_property.as_boxed_server_puller();
                    sensor_server.request_start()?;
                    sensor_servers.push(sensor_server);
                    endpoint_mappings.insert(
                        AgentCapabilities::SendSensorData,
                        puller_property.get_agent_endpoint(),
                    );
                    used_puller_indices.push(puller_property_index);
                }
                AgentCapabilities::ReceiveMotorData => {
                    let publisher_index =
                        self.try_get_publisher_property_index(&wanted_protocol)?;
                    let publisher_property = &self.available_publishers[publisher_index];
                    let mut publisher_server = publisher_property.as_boxed_server_publisher();
                    publisher_server.request_start()?;
                    motor_servers.push(publisher_server);
                    endpoint_mappings.insert(
                        AgentCapabilities::ReceiveMotorData,
                        publisher_property.get_agent_endpoint(),
                    );
                    used_publisher_indices.push(publisher_index);
                }
                AgentCapabilities::ReceiveNeuronVisualizations => {
                    // Prefer the last matching publisher for visualization so motor/viz publishers
                    // configured in order [motor, visualization] map correctly.
                    let publisher_index =
                        self.try_get_last_publisher_property_index(&wanted_protocol)?;
                    let publisher_property = &self.available_publishers[publisher_index];
                    let mut publisher_server = publisher_property.as_boxed_server_publisher();
                    publisher_server.request_start()?;
                    visualizer_servers.push(publisher_server);
                    endpoint_mappings.insert(
                        AgentCapabilities::ReceiveNeuronVisualizations,
                        publisher_property.get_agent_endpoint(),
                    );
                    used_publisher_indices.push(publisher_index);
                }
                AgentCapabilities::ReceiveSystemMessages => {
                    todo!()
                }
            }
        }

        // everything is good, take used properties out of circulation by exact index
        used_puller_indices.sort_unstable();
        used_puller_indices.dedup();
        for idx in used_puller_indices.into_iter().rev() {
            self.available_pullers.remove(idx);
        }

        used_publisher_indices.sort_unstable();
        used_publisher_indices.dedup();
        for idx in used_publisher_indices.into_iter().rev() {
            self.available_publishers.remove(idx);
        }

        // insert the servers into the cache
        for sensor_server in sensor_servers {
            let sensor_translator: SensorTranslator =
                SensorTranslator::new(agent_id, sensor_server);
            self.sensors.insert(agent_id, sensor_translator);
        }

        for motor_server in motor_servers {
            let motor_translator: MotorTranslator = MotorTranslator::new(agent_id, motor_server);
            self.motors.insert(agent_id, motor_translator);
        }

        for visualizer_server in visualizer_servers {
            let visualizer_translator: VisualizationTranslator =
                VisualizationTranslator::new(agent_id, visualizer_server);
            self.visualizations.insert(agent_id, visualizer_translator);
        }

        self.agent_identity_by_session.insert(agent_id, identity);
        self.all_registered_agents
            .insert(agent_id, (descriptor, agent_capabilities));
        self.agent_mapping_to_command_control_server_index
            .insert(agent_id, command_server_index);
        let now = Instant::now();
        self.last_inbound_activity_by_agent.insert(agent_id, now);
        self.last_command_control_activity_by_agent
            .insert(agent_id, now);

        Ok(endpoint_mappings)
    }

    /// Refresh liveness for a known agent because FEAGI received something from it.
    ///
    /// FEAGI treats any valid inbound message as proof of liveness: a
    /// command/control message (not just explicit heartbeat packets) or a sensory
    /// payload. Never call this for data FEAGI pushes to the agent.
    fn refresh_inbound_activity(&mut self, agent_id: AgentID) {
        self.last_inbound_activity_by_agent
            .insert(agent_id, Instant::now());
    }

    /// Record inbound command/control traffic from a registered agent (exclusive
    /// of server-driven motor/sensor/visualization pushes).
    fn refresh_command_control_activity(&mut self, agent_id: AgentID) {
        self.last_command_control_activity_by_agent
            .insert(agent_id, Instant::now());
    }

    /// Find the currently connected session with the same identity key.
    fn find_agent_id_by_identity(&self, identity: &AgentIdentityKey) -> Option<AgentID> {
        find_session_to_replace(
            self.agent_identity_by_session
                .iter()
                .map(|(id, key)| (*id, key)),
            identity,
        )
    }

    /// Periodically scan and remove stale agents that have exceeded heartbeat timeout.
    fn try_prune_stale_agents(&mut self) {
        if self.last_stale_check_at.elapsed() < self.liveness_config.stale_check_interval {
            return;
        }
        self.last_stale_check_at = Instant::now();

        let stale_ids: Vec<AgentID> = self
            .last_inbound_activity_by_agent
            .iter()
            .filter_map(|(agent_id, last_seen)| {
                if last_seen.elapsed() > self.liveness_config.heartbeat_timeout {
                    Some(*agent_id)
                } else {
                    None
                }
            })
            .collect();

        for stale_id in stale_ids {
            let stale_reason = format!(
                "stale heartbeat timeout exceeded ({:.3}s)",
                self.liveness_config.heartbeat_timeout.as_secs_f64()
            );
            self.deregister_agent_internal(stale_id, &stale_reason);
        }
    }

    /// Fully remove an agent and recycle all transport resources.
    ///
    /// This is the single teardown path used by both voluntary and forced
    /// deregistration.
    fn deregister_agent_internal(&mut self, agent_id: AgentID, reason: &str) {
        self.last_inbound_activity_by_agent.remove(&agent_id);
        self.last_command_control_activity_by_agent
            .remove(&agent_id);
        self.agent_mapping_to_command_control_server_index
            .remove(&agent_id);
        let descriptor = self
            .all_registered_agents
            .remove(&agent_id)
            .map(|(descriptor, _)| descriptor);
        let descriptor_text = descriptor
            .as_ref()
            .map(|item| format!("{:?}", item))
            .unwrap_or_else(|| "<unknown-descriptor>".to_string());
        info!(
            target: "feagi-agent",
            "Agent deregistered: agent_id={} descriptor={} reason={}",
            agent_id.to_base64(),
            descriptor_text,
            reason
        );
        self.device_registrations_by_agent.remove(&agent_id);
        self.declared_registrations_by_agent.remove(&agent_id);
        self.session_gates.remove(&agent_id);
        self.assignment_state.remove(&agent_id);
        self.accepted_sent_digest.remove(&agent_id);
        self.legacy_path_logged.remove(&agent_id);
        self.session_protocol_features.remove(&agent_id);

        if let Some(sensor) = self.sensors.remove(&agent_id) {
            self.available_pullers.push(sensor.into_puller_properties());
        }
        if let Some(motor) = self.motors.remove(&agent_id) {
            self.available_publishers
                .push(motor.into_publisher_properties());
        }
        if let Some(viz) = self.visualizations.remove(&agent_id) {
            self.available_publishers
                .push(viz.into_publisher_properties());
        }

        if let Some(identity) = self.agent_identity_by_session.remove(&agent_id) {
            self.session_id_by_identity.remove(&identity);
            // The descriptor-keyed view holds legacy agents only.
            if let AgentIdentityKey::LegacyDescriptor(legacy) = &identity {
                self.agent_id_by_descriptor.remove(legacy);
            }
        }
        if descriptor.is_some() {
            // Preserve descriptor-scoped device registrations across session teardown so
            // reconnecting agents can recover motor/sensory mapping state before they
            // resend AgentConfiguration. Session-scoped registrations are still removed.
        }
    }

    //endregion

    //endregion
}

#[cfg(test)]
mod poll_round_robin_tests {
    use super::FeagiAgentHandler;
    use std::collections::VecDeque;

    /// Each slot holds queued frames; polling a slot consumes one.
    fn run_poll(
        queues: &mut [VecDeque<u32>],
        start: usize,
        errors: &[usize],
    ) -> super::RoundResult<u32> {
        let count = queues.len();
        FeagiAgentHandler::poll_round_robin(count, start, |idx| {
            if errors.contains(&idx) {
                return Err("boom".to_string());
            }
            Ok(queues[idx].pop_front())
        })
    }

    #[test]
    fn two_pending_frames_both_delivered_none_lost() {
        let mut queues = vec![VecDeque::from([10]), VecDeque::from([20])];
        let (first, _) = run_poll(&mut queues, 0, &[]);
        assert_eq!(first, Some((0, 10)));
        // The second agent's frame was not consumed by the first poll.
        assert_eq!(queues[1].len(), 1);
        let (second, _) = run_poll(&mut queues, 1, &[]);
        assert_eq!(second, Some((1, 20)));
        let (third, _) = run_poll(&mut queues, 0, &[]);
        assert_eq!(third, None);
    }

    #[test]
    fn error_before_delivering_agent_is_reported_and_round_continues() {
        let mut queues = vec![VecDeque::new(), VecDeque::from([7])];
        let (delivered, errored) = run_poll(&mut queues, 0, &[0]);
        assert_eq!(delivered, Some((1, 7)));
        assert_eq!(errored.len(), 1);
        assert_eq!(errored[0].0, 0);
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use feagi_io::AgentID;

    fn descriptor(name: &str) -> AgentDescriptor {
        AgentDescriptor::new("Acme", name, 1).unwrap()
    }

    fn legacy(name: &str) -> AgentIdentityKey {
        AgentIdentityKey::LegacyDescriptor(descriptor(name))
    }

    #[test]
    fn non_v7_uuid_is_refused_by_server_check() {
        let request = RegistrationRequest::new(
            descriptor("a"),
            crate::AuthToken::new([1u8; 32]),
            vec![AgentCapabilities::SendSensorData],
            TransportProtocolImplementation::WebSocket,
        );
        // Build a v4 request the way a hostile client would: through JSON.
        let mut value = serde_json::to_value(&request).unwrap();
        value["agent_uuid"] = serde_json::json!(Uuid::from_u128(
            0x1234_5678_9abc_4def_8123_4567_89ab_cdef
        )
        .to_string());
        let hostile: RegistrationRequest = serde_json::from_value(value).unwrap();
        assert!(AgentIdentityKey::from_request(&hostile).is_err());
        let ok = request.with_agent_uuid(Uuid::now_v7()).unwrap();
        assert!(matches!(
            AgentIdentityKey::from_request(&ok),
            Ok(AgentIdentityKey::Uuid(_))
        ));
    }

    #[test]
    fn same_uuid_replaces_earlier_session() {
        let (s1, s2) = (AgentID::new_random(), AgentID::new_random());
        let id = AgentIdentityKey::Uuid(Uuid::now_v7());
        let other = AgentIdentityKey::Uuid(Uuid::now_v7());
        let sessions = [(s1, &other), (s2, &id)];
        assert_eq!(find_session_to_replace(sessions, &id), Some(s2));
    }

    #[test]
    fn different_uuids_with_same_descriptor_coexist() {
        // Identity keys ignore the descriptor, so equal descriptors do not collide.
        let (s1, s2) = (AgentID::new_random(), AgentID::new_random());
        let k1 = AgentIdentityKey::Uuid(Uuid::now_v7());
        let k2 = AgentIdentityKey::Uuid(Uuid::now_v7());
        assert_eq!(find_session_to_replace([(s1, &k1)], &k2), None);
        assert_eq!(find_session_to_replace([(s2, &k2)], &k1), None);
    }

    #[test]
    fn legacy_replaces_legacy_but_not_uuid_session() {
        let (s1, s2) = (AgentID::new_random(), AgentID::new_random());
        let uuid_key = AgentIdentityKey::Uuid(Uuid::now_v7());
        let old_legacy = legacy("a");
        assert_eq!(
            find_session_to_replace([(s1, &old_legacy)], &legacy("a")),
            Some(s1)
        );
        assert_eq!(
            find_session_to_replace([(s2, &uuid_key)], &legacy("a")),
            None
        );
        // and a UUID registration does not replace a legacy session
        assert_eq!(
            find_session_to_replace([(s1, &old_legacy)], &uuid_key),
            None
        );
    }

    #[test]
    fn session_uuid_accessor_set_and_cleared() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let (s1, s2) = (AgentID::new_random(), AgentID::new_random());
        let id = Uuid::now_v7();
        handler.register_logical_agent_with_identity(
            s1,
            descriptor("a"),
            vec![],
            AgentIdentityKey::Uuid(id),
        );
        handler.register_logical_agent(s2, descriptor("a"), vec![]);
        assert_eq!(handler.agent_uuid_for_session(s1), Some(id));
        assert_eq!(handler.agent_uuid_for_session(s2), None);
        handler.deregister_agent_internal(s1, "test");
        assert_eq!(handler.agent_uuid_for_session(s1), None);
    }
}

#[cfg(test)]
mod refused_session_tests {
    use super::*;
    use std::collections::VecDeque;

    fn descriptor(name: &str) -> AgentDescriptor {
        AgentDescriptor::new("Acme", name, 1).unwrap()
    }

    fn summary() -> SessionRefusalSummary {
        SessionRefusalSummary {
            error_code: "io_area_assigned_to_other_agent".to_string(),
            clash_count: 2,
        }
    }

    #[test]
    fn refused_flag_set_once_cleared_on_accept_and_on_deregister() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let (s1, s2) = (AgentID::new_random(), AgentID::new_random());
        for s in [s1, s2] {
            handler.register_logical_agent_with_identity(
                s,
                descriptor("a"),
                vec![],
                AgentIdentityKey::Uuid(Uuid::now_v7()),
            );
        }
        assert!(!handler.is_session_refused(s1));
        assert!(handler.mark_session_refused(s1, summary()));
        // Same refusal again is not new: the caller logs once.
        assert!(!handler.mark_session_refused(s1, summary()));
        assert!(handler.is_session_refused(s1));
        assert!(!handler.is_session_refused(s2));
        assert_eq!(handler.gated_session_ids().len(), 1);
        // A later accepted reconcile clears it.
        assert!(handler.clear_session_refused(s1));
        assert!(!handler.is_session_refused(s1));
        // Deregistration clears it too; the session stays registered while refused.
        handler.mark_session_refused(s2, summary());
        assert!(handler.get_all_registered_agents().contains_key(&s2));
        handler.deregister_agent_internal(s2, "test");
        assert!(!handler.is_session_refused(s2));
    }

    #[test]
    fn frames_of_refused_sessions_are_dropped_others_pass() {
        let (bad, good) = (AgentID::new_random(), AgentID::new_random());
        let mut refused = HashMap::new();
        refused.insert(bad, SessionGateReason::Refused(summary()));
        let mut queue: VecDeque<(AgentID, u32)> =
            VecDeque::from([(bad, 1), (bad, 2), (good, 3), (bad, 4)]);
        let got = first_frame_from_unrefused_session(&refused, 64, || queue.pop_front());
        assert_eq!(got, Some(3));
        // The refused frames before it were consumed; the one after stays queued.
        assert_eq!(queue.len(), 1);
        let none = first_frame_from_unrefused_session(&refused, 64, || queue.pop_front());
        assert_eq!(none, None);
        assert!(queue.is_empty());
    }

    #[test]
    fn flood_from_refused_session_is_bounded() {
        let bad = AgentID::new_random();
        let mut refused = HashMap::new();
        refused.insert(bad, SessionGateReason::Refused(summary()));
        let mut pulled = 0;
        let got = first_frame_from_unrefused_session(&refused, 8, || {
            pulled += 1;
            Some((bad, 0u32))
        });
        assert_eq!(got, None);
        assert_eq!(pulled, 8);
    }

    fn assignment(local: u16, assigned: u16) -> IoIndexAssignment {
        IoIndexAssignment {
            direction: "output".to_string(),
            unit: "Servo".to_string(),
            local_index: local,
            assigned_index: assigned,
        }
    }

    fn feature_session(handler: &mut FeagiAgentHandler) -> (AgentID, AgentIdentityKey) {
        let s = AgentID::new_random();
        let id = AgentIdentityKey::Uuid(Uuid::now_v7());
        handler.register_logical_agent_with_identity(s, descriptor("a"), vec![], id.clone());
        handler.set_session_protocol_features(
            s,
            vec![RegistrationRequest::IO_INDEX_ASSIGNMENT.to_string()],
        );
        (s, id)
    }

    #[test]
    fn uuid_session_without_the_feature_reconciles_as_legacy() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let s = AgentID::new_random();
        let id = AgentIdentityKey::Uuid(Uuid::now_v7());
        handler.register_logical_agent_with_identity(s, descriptor("a"), vec![], id.clone());
        assert_eq!(
            handler.reconcile_identity_for_session(s),
            Some(AgentIdentityKey::LegacyDescriptor(descriptor("a")))
        );
        // Stored identity is unchanged (replacement and ownership still use the UUID).
        assert_eq!(handler.identity_for_session(s), Some(&id));
        // It is never gated and its stored blobs are never rewritten.
        handler.set_device_registrations_by_agent(s, serde_json::json!({"u": 0}));
        assert_eq!(
            handler.record_reconcile_success(s, serde_json::json!({"u": 9}), &[assignment(0, 3)]),
            None
        );
        assert!(!handler.is_session_gated(s));
        assert_eq!(
            handler.get_device_registrations_by_agent(s),
            Some(&serde_json::json!({"u": 0}))
        );
        // With the feature it keeps its UUID identity.
        let (s2, id2) = feature_session(&mut handler);
        assert_eq!(handler.reconcile_identity_for_session(s2), Some(id2));
    }

    #[test]
    fn reassigned_session_is_gated_until_the_matching_ack() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let (s, _) = feature_session(&mut handler);
        let other = AgentID::new_random();
        let assignments = [assignment(0, 3)];
        let digest = assignment_digest(&assignments);
        handler.set_device_registrations_by_agent(s, serde_json::json!({"idx": 0}));
        let got = handler.record_reconcile_success(s, serde_json::json!({"idx": 3}), &assignments);
        assert_eq!(got.as_deref(), Some(digest.as_str()));
        assert_eq!(
            handler.session_gate(s),
            Some(&SessionGateReason::AwaitingAssignmentAck {
                digest: digest.clone()
            })
        );
        // Dropped sensory frames and no motor subscription: the gated set holds the session.
        assert!(handler.gated_session_ids().contains(&s));
        let gates = handler.session_gates.clone();
        let mut queue: std::collections::VecDeque<(AgentID, u32)> =
            [(s, 1), (other, 2)].into_iter().collect();
        assert_eq!(
            first_frame_from_unrefused_session(&gates, 64, || queue.pop_front()),
            Some(2)
        );
        // Stored blob is the assigned one, the declared one is kept.
        assert_eq!(
            handler.device_registrations_for_session(s),
            Some(&serde_json::json!({"idx": 3}))
        );
        assert_eq!(
            handler.declared_registrations_for_session(s),
            Some(&serde_json::json!({"idx": 0}))
        );
        // Wrong digest: still gated.
        assert!(!handler.handle_assignments_applied(s, "0000000000000000"));
        assert!(handler.is_session_gated(s));
        // Matching digest clears it.
        assert!(handler.handle_assignments_applied(s, &digest));
        assert!(!handler.is_session_gated(s));
        // The same reconcile again (genome reload, re-register) keeps it clear.
        handler.record_reconcile_success(s, serde_json::json!({"idx": 3}), &assignments);
        assert!(!handler.is_session_gated(s));
        // A different assignment set needs its own confirmation.
        handler.record_reconcile_success(s, serde_json::json!({"idx": 4}), &[assignment(0, 4)]);
        assert!(handler.is_session_gated(s));
        // Deregistering clears the gate.
        handler.deregister_agent_internal(s, "test");
        assert!(!handler.is_session_gated(s));
        assert!(!handler.assignment_state.contains_key(&s));
    }

    #[test]
    fn unchanged_indexes_never_gate_and_a_refusal_is_replaced_by_acceptance() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let (s, _) = feature_session(&mut handler);
        handler.record_reconcile_success(
            s,
            serde_json::json!({}),
            &[assignment(0, 0), assignment(1, 1)],
        );
        assert!(!handler.is_session_gated(s));
        handler.mark_session_refused(s, summary());
        assert!(handler.is_session_refused(s));
        handler.record_reconcile_success(s, serde_json::json!({}), &[assignment(0, 0)]);
        assert!(!handler.is_session_gated(s));
    }

    #[test]
    fn accepted_is_sent_once_per_digest_and_again_after_config_or_refusal() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let (s, _) = feature_session(&mut handler);
        assert!(handler.accepted_needs_sending(s, "d1"));
        handler.accepted_sent_digest.insert(s, "d1".to_string());
        assert!(!handler.accepted_needs_sending(s, "d1"));
        assert!(handler.accepted_needs_sending(s, "d2"));
        // The agent sends its configuration again: re-sent.
        let _ = handler.handle_messages_from_known_agent_ids(
            s,
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::AgentConfigurationDetails(
                    feagi_sensorimotor::configuration::jsonable::JSONInputOutputDefinition::new(),
                ),
            ),
        );
        assert!(handler.accepted_needs_sending(s, "d1"));
        handler.accepted_sent_digest.insert(s, "d1".to_string());
        handler.mark_session_refused(s, summary());
        assert!(handler.accepted_needs_sending(s, "d1"));
    }

    #[test]
    fn resent_config_keeps_the_assigned_view_and_updates_the_declared_blob() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let (s, _) = feature_session(&mut handler);
        handler.set_device_registrations_by_agent(s, serde_json::json!({"idx": 0}));
        handler.record_reconcile_success(s, serde_json::json!({"idx": 3}), &[assignment(0, 3)]);
        let _ = handler.handle_messages_from_known_agent_ids(
            s,
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::AgentConfigurationDetails(
                    feagi_sensorimotor::configuration::jsonable::JSONInputOutputDefinition::new(),
                ),
            ),
        );
        // Routing keeps seeing the assigned view until the reconcile rewrites it.
        assert_eq!(
            handler.device_registrations_for_session(s),
            Some(&serde_json::json!({"idx": 3}))
        );
        assert_ne!(
            handler.declared_registrations_for_session(s),
            Some(&serde_json::json!({"idx": 3}))
        );
    }

    #[test]
    fn session_registrations_prefer_identity_then_descriptor_then_session() {
        let mut handler = FeagiAgentHandler::new(Box::new(crate::server::auth::DummyAuth {}));
        let s = AgentID::new_random();
        let id = AgentIdentityKey::Uuid(Uuid::now_v7());
        handler.register_logical_agent_with_identity(s, descriptor("a"), vec![], id.clone());
        assert_eq!(handler.device_registrations_for_session(s), None);
        handler.set_device_registrations_by_agent(s, serde_json::json!({"from": "session"}));
        assert_eq!(
            handler.device_registrations_for_session(s),
            Some(&serde_json::json!({"from": "session"}))
        );
        handler.set_device_registrations_by_descriptor(
            s.to_base64(),
            descriptor("a"),
            serde_json::json!({"from": "descriptor"}),
        );
        assert_eq!(
            handler.device_registrations_for_session(s),
            Some(&serde_json::json!({"from": "descriptor"}))
        );
        handler.store_device_registrations_for_session(s, serde_json::json!({"from": "identity"}));
        assert_eq!(
            handler.device_registrations_for_session(s),
            Some(&serde_json::json!({"from": "identity"}))
        );
    }
}
