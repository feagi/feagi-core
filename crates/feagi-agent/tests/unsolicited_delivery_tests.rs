//! An unsolicited server message (one not sent as a reply to a request) reaches the client's
//! `poll_for_messages` over real loopback sockets: ZMQ Router/Dealer and websocket.

#![cfg(all(
    feature = "agent-server",
    feature = "agent-client",
    feature = "agent-transport-zmq",
    feature = "agent-transport-websocket-std"
))]

use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use feagi_agent::clients::{AgentRegistrationStatus, CommandControlAgent};
use feagi_agent::command_and_control::agent_embodiment_configuration_message::AgentEmbodimentConfigurationMessage;
use feagi_agent::command_and_control::FeagiMessage;
use feagi_agent::server::auth::DummyAuth;
use feagi_agent::server::{AgentLivenessConfig, FeagiAgentHandler};
use feagi_agent::{AgentCapabilities, AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::websocket::websocket_std::{
    FeagiWebSocketClientRequesterProperties, FeagiWebSocketServerPublisherProperties,
    FeagiWebSocketServerRouterProperties,
};
use feagi_io::protocol_implementations::zmq::{
    FeagiZmqClientRequesterProperties, FeagiZmqServerPublisherProperties,
    FeagiZmqServerRouterProperties,
};
use feagi_io::traits_and_enums::client::FeagiClientRequesterProperties;
use feagi_io::traits_and_enums::server::{
    FeagiServerPublisherProperties, FeagiServerRouterProperties,
};
use feagi_sensorimotor::configuration::jsonable::JSONInputOutputDefinition;

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// Registers, has the server answer a request with HeartBeat, then has it send an unsolicited
/// message; the client must receive that message. The client runs on its own thread because the
/// websocket client blocks on its handshake until the server polls.
fn run_unsolicited_delivery(
    router: Box<dyn FeagiServerRouterProperties>,
    publisher: Box<dyn FeagiServerPublisherProperties>,
    requester: Box<dyn FeagiClientRequesterProperties + Send>,
) {
    let mut handler = FeagiAgentHandler::new_with_liveness_config(
        Box::new(DummyAuth {}),
        AgentLivenessConfig::default(),
    );
    handler
        .add_and_start_command_control_server(router)
        .expect("start router");
    handler.add_publisher_server(publisher);

    let unsolicited = FeagiMessage::AgentConfiguration(
        AgentEmbodimentConfigurationMessage::ConfigurationRefused {
            error_code: "unsolicited_probe".to_string(),
            clashes: vec![],
        },
    );
    let (heartbeat_tx, heartbeat_rx) = mpsc::channel::<()>();
    let (result_tx, result_rx) = mpsc::channel::<Result<FeagiMessage, String>>();

    let client_thread = std::thread::spawn(move || {
        let result: Result<FeagiMessage, String> = (|| {
            let mut client = CommandControlAgent::new(requester);
            client.request_connect().map_err(|e| e.to_string())?;
            client
                .request_registration(
                    AgentDescriptor::new("neuraville", "unsolicited-test", 1)
                        .map_err(|e| e.to_string())?,
                    AuthToken::new([0u8; 32]),
                    vec![AgentCapabilities::ReceiveNeuronVisualizations],
                )
                .map_err(|e| e.to_string())?;
            let deadline = Instant::now() + Duration::from_secs(8);
            while !matches!(
                client.registration_status(),
                AgentRegistrationStatus::Registered(..)
            ) {
                client.poll_for_messages().map_err(|e| e.to_string())?;
                if Instant::now() > deadline {
                    return Err("registration timed out".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            // Solicited: AgentConfigurationDetails is answered with HeartBeat.
            client
                .send_message(
                    FeagiMessage::AgentConfiguration(
                        AgentEmbodimentConfigurationMessage::AgentConfigurationDetails(
                            JSONInputOutputDefinition::new(),
                        ),
                    ),
                    0,
                )
                .map_err(|e| e.to_string())?;
            loop {
                let (_, message) = client.poll_for_messages().map_err(|e| e.to_string())?;
                if matches!(message, Some(FeagiMessage::HeartBeat)) {
                    break;
                }
                if Instant::now() > deadline {
                    return Err("HeartBeat reply timed out".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            // Unsolicited: no request of this client is outstanding now.
            heartbeat_tx.send(()).map_err(|e| e.to_string())?;
            loop {
                let (_, message) = client.poll_for_messages().map_err(|e| e.to_string())?;
                if let Some(message) = message {
                    return Ok(message);
                }
                if Instant::now() > deadline {
                    return Err("unsolicited message not delivered".to_string());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        })();
        let _ = result_tx.send(result);
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut sent = false;
    loop {
        handler.poll_command_and_control().expect("server poll");
        if !sent && heartbeat_rx.try_recv().is_ok() {
            let agent_id = *handler
                .get_all_registered_agents()
                .keys()
                .next()
                .expect("registered agent");
            handler
                .send_message_to_agent(agent_id, unsolicited.clone(), 0)
                .expect("server sends unsolicited message");
            sent = true;
        }
        if let Ok(result) = result_rx.try_recv() {
            assert_eq!(result.expect("client flow"), unsolicited);
            break;
        }
        assert!(Instant::now() < deadline, "test timed out; sent={sent}");
        std::thread::sleep(Duration::from_millis(2));
    }
    client_thread.join().expect("client thread");
}

#[test]
fn zmq_unsolicited_server_message_reaches_client() {
    let (command, viz) = (free_port(), free_port());
    let command_url = format!("tcp://127.0.0.1:{command}");
    let viz_url = format!("tcp://127.0.0.1:{viz}");
    run_unsolicited_delivery(
        Box::new(FeagiZmqServerRouterProperties::new(&command_url, &command_url).expect("router")),
        Box::new(FeagiZmqServerPublisherProperties::new(&viz_url, &viz_url).expect("publisher")),
        Box::new(FeagiZmqClientRequesterProperties::new(&command_url).expect("requester")),
    );
}

#[test]
fn websocket_unsolicited_server_message_reaches_client() {
    let (command, viz) = (free_port(), free_port());
    let command_bind = format!("127.0.0.1:{command}");
    let command_remote = format!("ws://127.0.0.1:{command}");
    let viz_bind = format!("127.0.0.1:{viz}");
    let viz_remote = format!("ws://127.0.0.1:{viz}");
    run_unsolicited_delivery(
        Box::new(
            FeagiWebSocketServerRouterProperties::new_with_remote(&command_bind, &command_remote)
                .expect("router"),
        ),
        Box::new(
            FeagiWebSocketServerPublisherProperties::new(&viz_bind, &viz_remote)
                .expect("publisher"),
        ),
        Box::new(FeagiWebSocketClientRequesterProperties::new(&command_remote).expect("requester")),
    );
}
