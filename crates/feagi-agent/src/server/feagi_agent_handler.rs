use crate::command_and_control::agent_embodiment_configuration_message::AgentEmbodimentConfigurationMessage;
use crate::command_and_control::agent_registration_message::{
    AgentRegistrationMessage, DeregistrationResponse, RegistrationResponse,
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
    /// Device registrations by AgentID (active connections)
    device_registrations_by_agent: HashMap<AgentID, serde_json::Value>,
    /// Device registration payloads received via AgentConfiguration and awaiting
    /// immediate FEAGI runtime processing (e.g., IO cortical auto-create).
    pending_agent_configurations: Vec<(AgentID, serde_json::Value)>,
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
            device_registrations_by_agent: HashMap::new(),
            pending_agent_configurations: Vec::new(),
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
        self.device_registrations_by_descriptor
            .insert(agent_descriptor.clone(), device_registrations);
        self.agent_id_by_descriptor
            .insert(agent_descriptor, agent_id_base64);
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
        self.device_registrations_by_agent
            .insert(agent_id, device_registrations);
    }

    /// Drain and return queued AgentConfiguration payloads received from agents.
    ///
    /// FEAGI runtime can use this to perform deterministic follow-up processing
    /// immediately after command/control ingestion.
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
            let agent_descriptor = self.all_registered_agents.get(&agent_id)?;
            let agent_id = self
                .agent_id_by_descriptor
                .get(&agent_descriptor.0)?
                .clone();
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

    pub fn poll_agent_sensors(&mut self) -> Result<Option<FeagiByteContainer>, FeagiAgentError> {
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
            return Ok(Some(data));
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
                        // auth passed; if the same descriptor is already connected, replace it
                        // before this registration so the new session always gets a reply
                        // and the sensor endpoint that goes with it. A fresh heartbeat on
                        // the old session must not keep that session (and a dead sensor
                        // socket) registered.
                        if let Some(existing_agent_id) = self
                            .find_agent_id_by_descriptor(registration_request.agent_descriptor())
                        {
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
                self.set_device_registrations_by_agent(agent_id, device_regs.clone());
                if let Some((descriptor, _)) = self.all_registered_agents.get(&agent_id) {
                    self.set_device_registrations_by_descriptor(
                        agent_id.to_base64(),
                        descriptor.clone(),
                        device_regs.clone(),
                    );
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

    /// Find currently connected agent by descriptor value.
    fn find_agent_id_by_descriptor(&self, descriptor: &AgentDescriptor) -> Option<AgentID> {
        self.all_registered_agents
            .iter()
            .find_map(|(agent_id, (existing_descriptor, _))| {
                if existing_descriptor == descriptor {
                    Some(*agent_id)
                } else {
                    None
                }
            })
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

        if let Some(descriptor) = descriptor {
            self.agent_id_by_descriptor.remove(&descriptor);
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
