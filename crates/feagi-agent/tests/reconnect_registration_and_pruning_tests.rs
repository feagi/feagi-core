//! Reconnect registration ordering and stale-agent pruning over a live in-process server.
//!
//! These tests drive a real [`FeagiAgentHandler`] (ZMQ transports on loopback, the transport the
//! Python and Rust SDKs use) with real [`CommandControlAgent`] clients, stepped from one thread so
//! ordering is deterministic. ZMQ is used because its client queues a request and drops what is
//! still queued when the socket is disconnected (linger 0), which is the behaviour the rebuild
//! ordering must survive; the WebSocket client sends synchronously and cannot show it.
//!
//! Registration: a registration for a descriptor that already has a session replaces that
//! session and answers the new one, including while that session's last command/control
//! message is younger than twice `stale_check_interval`. A known session that sends
//! registration again is answered the same way. `RegistrationResponse::AlreadyRegistered`
//! remains in the protocol for clients; this server does not emit it for a duplicate
//! descriptor.
//!
//! Pruning: the stale pruner counts only what the client sends to FEAGI. Data FEAGI pushes to the
//! client must not keep a dead client registered, and a client that streams sensory data must stay
//! registered even if it rarely sends a heartbeat.

#![cfg(all(
    feature = "agent-server",
    feature = "agent-client",
    feature = "agent-transport-zmq"
))]

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use feagi_agent::clients::recovery::{
    run_recovery_tick_with_snapshot, HealthSnapshot, HealthWatcher, RebuildableSession,
    ReconnectDecision, ReconnectPolicy, ReconnectPolicyConfig,
};
use feagi_agent::clients::{AgentRegistrationStatus, CommandControlAgent};
use feagi_agent::command_and_control::agent_registration_message::{
    AgentRegistrationMessage, DeregistrationResponse, RegistrationResponse,
};
use feagi_agent::command_and_control::FeagiMessage;
use feagi_agent::server::auth::DummyAuth;
use feagi_agent::server::{AgentLivenessConfig, FeagiAgentHandler};
use feagi_agent::{AgentCapabilities, AgentDescriptor, AuthToken, FeagiAgentError};
use feagi_io::protocol_implementations::zmq::{
    FeagiZmqClientPusherProperties, FeagiZmqClientRequesterProperties,
    FeagiZmqServerPublisherProperties, FeagiZmqServerPullerProperties,
    FeagiZmqServerRouterProperties,
};
use feagi_io::traits_and_enums::client::FeagiClientPusherProperties;
use feagi_io::traits_and_enums::server::{
    FeagiServer, FeagiServerPuller, FeagiServerPullerProperties,
};
use feagi_io::traits_and_enums::shared::{
    FeagiEndpointState, TransportProtocolEndpoint, TransportProtocolImplementation,
};
use feagi_io::AgentID;
use feagi_io::FeagiNetworkError;
use feagi_serialization::FeagiByteContainer;
use feagi_structures::FeagiJSON;

/// Step interval for the single-threaded drivers. Not a tuning knob: it only bounds busy-looping.
const STEP: Duration = Duration::from_millis(2);
/// Upper bound for any single wait in these tests.
const WAIT_LIMIT: Duration = Duration::from_secs(5);

/// Server-side stale-scan interval for the registration tests. `guard_window` is twice this
/// interval: the dead-link test still waits that long before registering again.
const REGISTRATION_STALE_CHECK_INTERVAL: Duration = Duration::from_millis(500);

fn guard_window() -> Duration {
    REGISTRATION_STALE_CHECK_INTERVAL * 2
}

fn reserve_free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("failed to bind ephemeral port")
        .local_addr()
        .expect("failed to read local addr")
        .port()
}

fn endpoint_url(endpoint: &TransportProtocolEndpoint) -> String {
    match endpoint {
        TransportProtocolEndpoint::WebSocket(url) => url.as_str().to_string(),
        TransportProtocolEndpoint::Zmq(url) => url.as_str().to_string(),
    }
}

/// An in-process FEAGI server: one command/control router plus optional data endpoints.
struct TestServer {
    handler: FeagiAgentHandler,
    registration_remote: String,
}

impl TestServer {
    fn new(config: AgentLivenessConfig, with_sensory: bool, with_visualization: bool) -> Self {
        let registration_port = reserve_free_port();
        let registration_remote = format!("tcp://127.0.0.1:{registration_port}");

        let mut handler =
            FeagiAgentHandler::new_with_liveness_config(Box::new(DummyAuth {}), config);
        handler
            .add_and_start_command_control_server(Box::new(
                FeagiZmqServerRouterProperties::new(&registration_remote, &registration_remote)
                    .expect("router properties"),
            ))
            .expect("start command/control router");

        if with_sensory {
            let port = reserve_free_port();
            handler.add_puller_server(Box::new(
                FeagiZmqServerPullerProperties::new(
                    &format!("tcp://127.0.0.1:{port}"),
                    &format!("tcp://127.0.0.1:{port}"),
                )
                .expect("puller properties"),
            ));
        }
        if with_visualization {
            let port = reserve_free_port();
            handler.add_publisher_server(Box::new(
                FeagiZmqServerPublisherProperties::new(
                    &format!("tcp://127.0.0.1:{port}"),
                    &format!("tcp://127.0.0.1:{port}"),
                )
                .expect("publisher properties"),
            ));
        }

        Self {
            handler,
            registration_remote,
        }
    }

    fn new_client(&self) -> CommandControlAgent {
        CommandControlAgent::new(Box::new(
            FeagiZmqClientRequesterProperties::new(&self.registration_remote)
                .expect("requester properties"),
        ))
    }

    /// Run one server polling pass.
    fn step(&mut self) {
        self.handler
            .poll_command_and_control()
            .expect("server poll_command_and_control failed");
    }

    /// Step the server for `duration` without any client activity.
    fn run_for(&mut self, duration: Duration) {
        let end = Instant::now() + duration;
        while Instant::now() < end {
            self.step();
            sleep(STEP);
        }
    }

    /// Connect `client` and register it, stepping the server until the response arrives.
    ///
    /// Returns the client-side error (for example `Client already registered!`) when the server
    /// rejects the registration.
    fn register(
        &mut self,
        client: &mut CommandControlAgent,
        descriptor: &AgentDescriptor,
        capabilities: Vec<AgentCapabilities>,
    ) -> Result<(AgentID, Vec<(AgentCapabilities, TransportProtocolEndpoint)>), FeagiAgentError>
    {
        client.request_connect()?;
        client.request_registration(descriptor.clone(), AuthToken::new([0u8; 32]), capabilities)?;
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            self.step();
            client.poll_for_messages()?;
            if let AgentRegistrationStatus::Registered(agent_id, endpoints) =
                client.registration_status()
            {
                let endpoints = endpoints
                    .iter()
                    .map(|(capability, endpoint)| (*capability, endpoint.clone()))
                    .collect();
                return Ok((*agent_id, endpoints));
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for a registration response"
            );
            sleep(STEP);
        }
    }

    /// Register on a socket that is already connected. `register` calls `request_connect`,
    /// which refuses a socket that is already active.
    fn register_on_open_socket(
        &mut self,
        client: &mut CommandControlAgent,
        descriptor: &AgentDescriptor,
        capabilities: Vec<AgentCapabilities>,
    ) -> Result<(AgentID, Vec<(AgentCapabilities, TransportProtocolEndpoint)>), FeagiAgentError>
    {
        client.request_registration(descriptor.clone(), AuthToken::new([0u8; 32]), capabilities)?;
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            self.step();
            let (_, message) = client.poll_for_messages()?;
            if let Some(FeagiMessage::AgentRegistration(
                AgentRegistrationMessage::ServerRespondsRegistration(response),
            )) = message
            {
                return match response {
                    RegistrationResponse::Success(agent_id, endpoints) => {
                        let endpoints = endpoints
                            .iter()
                            .map(|(capability, endpoint)| (*capability, endpoint.clone()))
                            .collect();
                        Ok((agent_id, endpoints))
                    }
                    other => Err(FeagiAgentError::ConnectionFailed(format!(
                        "registration rejected: {other:?}"
                    ))),
                };
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for a registration response"
            );
            sleep(STEP);
        }
    }

    /// Send one heartbeat and step until the server's reply reaches the client, so the server
    /// has certainly recorded the command/control activity.
    fn heartbeat(&mut self, client: &mut CommandControlAgent) {
        client.send_heartbeat().expect("send heartbeat");
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            self.step();
            let (_, message) = client.poll_for_messages().expect("client poll");
            if matches!(message, Some(FeagiMessage::HeartBeat)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for heartbeat");
            sleep(STEP);
        }
    }

    /// Request deregistration and step until the server acknowledges it.
    fn deregister_and_wait_for_ack(&mut self, client: &mut CommandControlAgent) {
        client
            .request_deregistration(Some("rebuild".to_string()))
            .expect("request deregistration");
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            self.step();
            client.poll_for_messages().expect("client poll");
            if matches!(
                client.registration_status(),
                AgentRegistrationStatus::NotRegistered
            ) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the deregistration acknowledgement"
            );
            sleep(STEP);
        }
    }

    fn registered_ids(&self) -> Vec<AgentID> {
        self.handler
            .get_all_registered_agents()
            .keys()
            .copied()
            .collect()
    }
}

fn descriptor(agent_name: &str) -> AgentDescriptor {
    AgentDescriptor::new("neuraville", agent_name, 1).expect("descriptor inputs must be valid")
}

fn registration_config() -> AgentLivenessConfig {
    AgentLivenessConfig {
        heartbeat_timeout: Duration::from_secs(60),
        stale_check_interval: REGISTRATION_STALE_CHECK_INTERVAL,
    }
}

const VIZ: AgentCapabilities = AgentCapabilities::ReceiveNeuronVisualizations;

//region Registration ordering on reconnect

#[test]
fn second_registration_within_the_old_window_replaces_the_existing_session() {
    let mut server = TestServer::new(registration_config(), false, true);
    let agent = descriptor("rebuild-order-old");

    let mut old_client = server.new_client();
    let (old_id, _) = server
        .register(&mut old_client, &agent, vec![VIZ])
        .expect("first registration");
    // A heartbeat is in flight right before the second registration, so the old session is
    // inside the window that used to reject duplicates.
    server.heartbeat(&mut old_client);

    let mut new_client = server.new_client();
    let (new_id, _) = server
        .register(&mut new_client, &agent, vec![VIZ])
        .expect("a second registration inside the old window must replace the session");

    assert_ne!(old_id, new_id);
    assert_eq!(
        server.registered_ids(),
        vec![new_id],
        "the old session must be replaced, not kept alongside"
    );
}

#[test]
fn known_session_reregistration_receives_a_registration_reply() {
    let mut server = TestServer::new(registration_config(), false, true);
    let agent = descriptor("known-reregister");
    let mut client = server.new_client();
    let (agent_id, _) = server
        .register(&mut client, &agent, vec![VIZ])
        .expect("first registration");
    server.heartbeat(&mut client);

    let (replied_id, endpoints) = server
        .register_on_open_socket(&mut client, &agent, vec![VIZ])
        .expect("a known session's re-registration must be answered");

    assert!(!endpoints.is_empty(), "the reply must carry endpoints");
    assert_eq!(replied_id, agent_id);
    assert_eq!(server.registered_ids(), vec![agent_id]);
}

#[test]
fn new_rebuild_ordering_registers_on_the_first_try() {
    let mut server = TestServer::new(registration_config(), false, true);
    let agent = descriptor("rebuild-order-new");

    let mut old_client = server.new_client();
    let (old_id, _) = server
        .register(&mut old_client, &agent, vec![VIZ])
        .expect("first registration");
    // The same in-flight heartbeat as in the old-ordering test.
    server.heartbeat(&mut old_client);

    server.deregister_and_wait_for_ack(&mut old_client);
    old_client
        .request_disconnect()
        .expect("disconnect old socket");
    drop(old_client);

    let mut new_client = server.new_client();
    let (new_id, _) = server
        .register(&mut new_client, &agent, vec![VIZ])
        .expect("re-registration must succeed on the first try");

    assert_ne!(old_id, new_id);
    assert_eq!(server.registered_ids(), vec![new_id]);
}

#[test]
fn dead_link_registration_replaces_the_old_session_after_the_ack_budget() {
    let mut server = TestServer::new(registration_config(), false, true);
    let agent = descriptor("rebuild-dead-link");

    let mut old_client = server.new_client();
    let (old_id, _) = server
        .register(&mut old_client, &agent, vec![VIZ])
        .expect("first registration");
    server.heartbeat(&mut old_client);

    // Dead link: the deregistration never reaches the server, so no acknowledgement arrives.
    // The client waits out its ack budget (the server keeps serving), then proceeds.
    let ack_budget = guard_window() + Duration::from_millis(200);
    server.run_for(ack_budget);
    assert!(
        matches!(
            old_client.registration_status(),
            AgentRegistrationStatus::Registered(_, _)
        ),
        "no acknowledgement can arrive on a dead link"
    );
    drop(old_client);

    let mut new_client = server.new_client();
    let (new_id, _) = server
        .register(&mut new_client, &agent, vec![VIZ])
        .expect("registration after the ack budget must replace the old session");

    assert_ne!(old_id, new_id);
    assert_eq!(
        server.registered_ids(),
        vec![new_id],
        "the old session must be replaced, not kept alongside"
    );
}

/// Real ZMQ PULL around a flag the test sets. A peer disconnect does not move a PULL
/// socket to `Errored` (recv returns EAGAIN), so the test trips `poll` into that state.
/// `confirm_error_and_close` then unbinds, and the recycled properties mint a new puller.
struct TrippingPullerProperties {
    local: String,
    remote: String,
    trip: Arc<AtomicBool>,
}

struct TrippingPuller {
    inner: Box<dyn FeagiServerPuller>,
    trip: Arc<AtomicBool>,
    override_state: Option<FeagiEndpointState>,
    local: String,
    remote: String,
}

impl FeagiServerPullerProperties for TrippingPullerProperties {
    fn as_boxed_server_puller(&self) -> Box<dyn FeagiServerPuller> {
        let inner_props = FeagiZmqServerPullerProperties::new(&self.local, &self.remote)
            .expect("puller properties");
        Box::new(TrippingPuller {
            inner: inner_props.as_boxed_server_puller(),
            trip: self.trip.clone(),
            override_state: None,
            local: self.local.clone(),
            remote: self.remote.clone(),
        })
    }

    fn get_bind_point(&self) -> TransportProtocolEndpoint {
        FeagiZmqServerPullerProperties::new(&self.local, &self.remote)
            .expect("puller properties")
            .get_bind_point()
    }

    fn get_agent_endpoint(&self) -> TransportProtocolEndpoint {
        FeagiZmqServerPullerProperties::new(&self.local, &self.remote)
            .expect("puller properties")
            .get_agent_endpoint()
    }

    fn get_protocol(&self) -> TransportProtocolImplementation {
        TransportProtocolImplementation::Zmq
    }
}

impl FeagiServer for TrippingPuller {
    fn poll(&mut self) -> &FeagiEndpointState {
        if self.trip.load(Ordering::Relaxed) {
            self.override_state = Some(FeagiEndpointState::Errored(
                FeagiNetworkError::ReceiveFailed("injected sensor socket failure".to_string()),
            ));
            return self
                .override_state
                .as_ref()
                .expect("tripped sensor state is set above");
        }
        self.override_state = None;
        self.inner.poll()
    }

    fn request_start(&mut self) -> Result<(), FeagiNetworkError> {
        self.inner.request_start()
    }

    fn request_stop(&mut self) -> Result<(), FeagiNetworkError> {
        self.inner.request_stop()
    }

    fn confirm_error_and_close(&mut self) -> Result<(), FeagiNetworkError> {
        if self.override_state.take().is_some() {
            let state = self.inner.poll().clone();
            return match state {
                FeagiEndpointState::ActiveWaiting | FeagiEndpointState::ActiveHasData => {
                    self.inner.request_stop()
                }
                FeagiEndpointState::Errored(_) => self.inner.confirm_error_and_close(),
                FeagiEndpointState::Inactive => Ok(()),
                FeagiEndpointState::Pending => self.inner.request_stop(),
            };
        }
        self.inner.confirm_error_and_close()
    }

    fn get_bind_point(&self) -> TransportProtocolEndpoint {
        self.inner.get_bind_point()
    }

    fn get_agent_endpoint(&self) -> TransportProtocolEndpoint {
        self.inner.get_agent_endpoint()
    }

    fn get_protocol(&self) -> TransportProtocolImplementation {
        self.inner.get_protocol()
    }
}

impl FeagiServerPuller for TrippingPuller {
    fn consume_retrieved_data(&mut self) -> Result<&[u8], FeagiNetworkError> {
        self.inner.consume_retrieved_data()
    }

    fn as_boxed_puller_properties(&self) -> Box<dyn FeagiServerPullerProperties> {
        Box::new(TrippingPullerProperties {
            local: self.local.clone(),
            remote: self.remote.clone(),
            trip: self.trip.clone(),
        })
    }
}

#[test]
fn sensor_socket_error_deregisters_despite_heartbeats_then_reregistration_receives_frames() {
    let trip = Arc::new(AtomicBool::new(false));
    let mut server = TestServer::new(registration_config(), false, false);
    let port = reserve_free_port();
    let url = format!("tcp://127.0.0.1:{port}");
    server
        .handler
        .add_puller_server(Box::new(TrippingPullerProperties {
            local: url.clone(),
            remote: url,
            trip: trip.clone(),
        }));

    let agent = descriptor("sensor-socket-error");
    let mut client = server.new_client();
    let (agent_id, _) = server
        .register(&mut client, &agent, vec![AgentCapabilities::SendSensorData])
        .expect("registration");
    server.heartbeat(&mut client);

    trip.store(true, Ordering::Relaxed);
    // Heartbeats still succeed. That must not keep the dead sensor session registered.
    server.heartbeat(&mut client);
    server.handler.poll_agent_sensors().expect("poll sensors");
    assert!(
        !server.registered_ids().contains(&agent_id),
        "a sensor socket error must deregister the session while heartbeats continue"
    );

    client.send_heartbeat().expect("heartbeat after deregister");
    let deadline = Instant::now() + WAIT_LIMIT;
    let mut answer = None;
    while Instant::now() < deadline && answer.is_none() {
        server.step();
        let (_, message) = client.poll_for_messages().expect("client poll");
        if message.is_some() {
            answer = message;
        }
        sleep(STEP);
    }
    assert_eq!(
        answer,
        Some(FeagiMessage::AgentRegistration(
            AgentRegistrationMessage::ServerRespondsDeregistration(
                DeregistrationResponse::NotRegistered
            )
        )),
        "the next heartbeat must be told the session is gone"
    );
    assert!(
        matches!(
            client.registration_status(),
            AgentRegistrationStatus::NotRegistered
        ),
        "the client must clear its registered state on NotRegistered"
    );

    trip.store(false, Ordering::Relaxed);
    let (new_id, endpoints) = server
        .register_on_open_socket(&mut client, &agent, vec![AgentCapabilities::SendSensorData])
        .expect("client re-registers");
    assert_eq!(server.registered_ids(), vec![new_id]);

    let sensory_endpoint = endpoints
        .iter()
        .find(|(capability, _)| *capability == AgentCapabilities::SendSensorData)
        .map(|(_, endpoint)| endpoint_url(endpoint))
        .expect("sensory endpoint in the registration response");
    let mut pusher = FeagiZmqClientPusherProperties::new(&sensory_endpoint)
        .expect("pusher properties")
        .as_boxed_client_pusher();
    pusher.request_connect().expect("sensory connect");

    let mut frame = FeagiByteContainer::new_empty();
    frame
        .overwrite_byte_data_with_single_struct_data(&FeagiJSON::new_empty(), 0)
        .expect("build sensory frame");
    let mut frames_received = 0usize;
    let end = Instant::now() + WAIT_LIMIT;
    while Instant::now() < end && frames_received == 0 {
        server.step();
        if matches!(pusher.poll(), FeagiEndpointState::ActiveWaiting) {
            pusher
                .publish_data(frame.get_byte_ref())
                .expect("publish sensory frame");
        }
        if server
            .handler
            .poll_agent_sensors()
            .expect("poll sensors")
            .is_some()
        {
            frames_received += 1;
        }
        sleep(STEP);
    }
    assert!(
        frames_received > 0,
        "sensor frames must reach poll_agent_sensors after re-registration"
    );
    assert!(server.registered_ids().contains(&new_id));
}

//endregion

//region Stale pruning counts only inbound traffic

const PRUNE_HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(400);

fn pruning_config() -> AgentLivenessConfig {
    AgentLivenessConfig {
        heartbeat_timeout: PRUNE_HEARTBEAT_TIMEOUT,
        stale_check_interval: Duration::from_millis(20),
    }
}

#[test]
fn pruner_drops_a_client_that_only_receives_pushes() {
    let mut server = TestServer::new(pruning_config(), false, true);
    let mut client = server.new_client();
    let (agent_id, _) = server
        .register(&mut client, &descriptor("push-only"), vec![VIZ])
        .expect("registration");

    // The client now goes quiet: it is never polled and never sends. FEAGI keeps pushing to it.
    let payload = FeagiByteContainer::new_empty();
    let mut pushes_sent = 0usize;
    let deadline = Instant::now() + PRUNE_HEARTBEAT_TIMEOUT * 4;
    while Instant::now() < deadline && server.registered_ids().contains(&agent_id) {
        server.step();
        server
            .handler
            .poll_agent_visualizers()
            .expect("poll visualizers");
        if server
            .handler
            .send_visualization_data_to_agent(agent_id, &payload)
            .is_ok()
        {
            pushes_sent += 1;
        }
        sleep(STEP);
    }

    assert!(
        pushes_sent > 0,
        "the test must actually push data to the client"
    );
    assert!(
        !server.registered_ids().contains(&agent_id),
        "a client that sends nothing must be pruned although FEAGI keeps pushing to it \
         ({pushes_sent} pushes sent)"
    );
}

#[test]
fn pruner_keeps_a_client_that_streams_sensory_data_without_heartbeats() {
    let mut server = TestServer::new(pruning_config(), true, false);
    let mut client = server.new_client();
    let (agent_id, endpoints) = server
        .register(
            &mut client,
            &descriptor("sensory-streamer"),
            vec![AgentCapabilities::SendSensorData],
        )
        .expect("registration");
    let sensory_endpoint = endpoints
        .iter()
        .find(|(capability, _)| *capability == AgentCapabilities::SendSensorData)
        .map(|(_, endpoint)| endpoint_url(endpoint))
        .expect("sensory endpoint in the registration response");

    let mut pusher = FeagiZmqClientPusherProperties::new(&sensory_endpoint)
        .expect("pusher properties")
        .as_boxed_client_pusher();
    pusher.request_connect().expect("sensory connect");

    // Stream sensory frames for three heartbeat timeouts. The client sends no heartbeat at all
    // after registering, so only the sensory traffic can keep it registered.
    // The server drops empty containers (no structures) before they count as sensory data, so
    // the frame carries one (empty) JSON structure.
    let mut frame = FeagiByteContainer::new_empty();
    frame
        .overwrite_byte_data_with_single_struct_data(&FeagiJSON::new_empty(), 0)
        .expect("build sensory frame");
    let mut frames_received = 0usize;
    let end = Instant::now() + PRUNE_HEARTBEAT_TIMEOUT * 3;
    while Instant::now() < end {
        server.step();
        if matches!(pusher.poll(), FeagiEndpointState::ActiveWaiting) {
            pusher
                .publish_data(frame.get_byte_ref())
                .expect("publish sensory frame");
        }
        if server
            .handler
            .poll_agent_sensors()
            .expect("poll sensors")
            .is_some()
        {
            frames_received += 1;
        }
        assert!(
            server.registered_ids().contains(&agent_id),
            "a client streaming sensory data must not be pruned (frames so far: {frames_received})"
        );
        sleep(STEP);
    }
    assert!(
        frames_received > 0,
        "the test must actually deliver sensory frames to the server"
    );

    // Once the stream stops the same client goes stale: the pruner is still active.
    let deadline = Instant::now() + PRUNE_HEARTBEAT_TIMEOUT * 4;
    while Instant::now() < deadline && server.registered_ids().contains(&agent_id) {
        server.step();
        sleep(STEP);
    }
    assert!(
        !server.registered_ids().contains(&agent_id),
        "a silent client must be pruned once its sensory stream stops"
    );
}

//endregion

//region Genome upload deregisters every agent: the client must be told and re-register

/// A client session over the in-process server, rebuilt the way the SDK rebuilds it.
struct ServerBackedSession {
    server: TestServer,
    client: CommandControlAgent,
    agent: AgentDescriptor,
    rebuilds: u32,
}

impl RebuildableSession for ServerBackedSession {
    fn rebuild(&mut self, _reason: &str) -> Result<(), FeagiAgentError> {
        self.rebuilds += 1;
        let _ = self.client.request_disconnect();
        self.client = self.server.new_client();
        self.server
            .register(&mut self.client, &self.agent, vec![VIZ])
            .map(|_| ())
    }
}

#[test]
fn genome_upload_deregistration_is_answered_to_the_next_heartbeat_and_the_client_re_registers() {
    let mut server = TestServer::new(registration_config(), false, true);
    let agent = descriptor("genome-upload-recovery");
    let mut client = server.new_client();
    server
        .register(&mut client, &agent, vec![VIZ])
        .expect("first registration");
    server.heartbeat(&mut client);

    // Genome upload: FEAGI force-deregisters every agent and tells nobody.
    let dropped = server
        .handler
        .force_deregister_all_agents("forced by genome transition");
    assert_eq!(dropped.len(), 1);
    assert!(server.registered_ids().is_empty());

    // The client's next heartbeat reaches FEAGI as a message from an unknown agent. It must be
    // answered with NotRegistered, not dropped.
    client.send_heartbeat().expect("send heartbeat");
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut answer = None;
    while Instant::now() < deadline && answer.is_none() {
        server.step();
        let (_, message) = client.poll_for_messages().expect("client poll");
        answer = message;
        sleep(STEP);
    }
    assert_eq!(
        answer,
        Some(FeagiMessage::AgentRegistration(
            AgentRegistrationMessage::ServerRespondsDeregistration(
                DeregistrationResponse::NotRegistered
            )
        )),
        "a heartbeat from a deregistered agent was dropped without an answer"
    );
    assert!(
        matches!(
            client.registration_status(),
            AgentRegistrationStatus::NotRegistered
        ),
        "the client must clear its registered state on NotRegistered"
    );

    // The recovery driver now sees the level trigger and re-registers.
    let mut session = ServerBackedSession {
        server,
        client,
        agent,
        rebuilds: 0,
    };
    let not_registered = matches!(
        session.client.registration_status(),
        AgentRegistrationStatus::NotRegistered
    );
    let mut watcher = HealthWatcher::new();
    let mut policy = ReconnectPolicy::new(ReconnectPolicyConfig {
        cooldown_ms: 1_000,
        max_consecutive_failures: 3,
        trigger_on_session_changed: true,
        trigger_on_genome_changed: true,
        trigger_on_genome_load_completed: true,
        trigger_on_back_online: true,
        trigger_on_brain_ready: false,
        trigger_on_transport_send_failed: true,
    });
    let report = run_recovery_tick_with_snapshot(
        &mut session,
        &mut watcher,
        &mut policy,
        Ok(HealthSnapshot {
            feagi_session: Some(1),
            genome_num: Some(1),
            genome_timestamp: Some(1),
            genome_loading: false,
            genome_availability: true,
            brain_readiness: true,
        }),
        false,
        not_registered,
        0,
    );
    assert!(matches!(
        report.decision,
        ReconnectDecision::AttemptNow { .. }
    ));
    assert!(report.rebuild_succeeded, "{:?}", report.rebuild_error);
    assert_eq!(session.rebuilds, 1);
    assert_eq!(session.server.registered_ids().len(), 1);
}

//endregion
