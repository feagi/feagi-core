//! `ConfigurationAccepted` / `ConfigurationRefused` go only to sessions that declared
//! `io_index_assignment`; the new client decodes and exposes them. Real ZMQ loopback sockets.

#![cfg(all(
    feature = "agent-server",
    feature = "agent-client",
    feature = "agent-transport-zmq"
))]

use std::net::TcpListener;
use std::time::{Duration, Instant};

use feagi_agent::clients::{AgentRegistrationStatus, CommandControlAgent};
use feagi_agent::command_and_control::agent_embodiment_configuration_message::{
    AgentEmbodimentConfigurationMessage, ConfigurationClash, IoIndexAssignment,
};
use feagi_agent::command_and_control::agent_registration_message::RegistrationRequest;
use feagi_agent::command_and_control::FeagiMessage;
use feagi_agent::server::auth::DummyAuth;
use feagi_agent::server::{AgentLivenessConfig, FeagiAgentHandler, SessionRefusalSummary};
use feagi_agent::{AgentCapabilities, AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::{
    FeagiZmqClientRequesterProperties, FeagiZmqServerPublisherProperties,
    FeagiZmqServerRouterProperties,
};
use feagi_io::AgentID;

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

fn pump(handler: &mut FeagiAgentHandler, clients: &mut [&mut CommandControlAgent], ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        handler.poll_command_and_control().expect("server poll");
        for client in clients.iter_mut() {
            client.poll_for_messages().expect("client poll");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn register(
    handler: &mut FeagiAgentHandler,
    client: &mut CommandControlAgent,
    url: &str,
    name: &str,
) -> AgentID {
    let _ = url;
    client.request_connect().expect("connect");
    client
        .request_registration(
            AgentDescriptor::new("neuraville", name, 1).expect("descriptor"),
            AuthToken::new([0u8; 32]),
            vec![AgentCapabilities::ReceiveNeuronVisualizations],
        )
        .expect("register request");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        handler.poll_command_and_control().expect("server poll");
        client.poll_for_messages().expect("client poll");
        if let AgentRegistrationStatus::Registered(id, _) = client.registration_status() {
            return *id;
        }
        assert!(
            Instant::now() < deadline,
            "registration timed out for {name}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn accepted() -> FeagiMessage {
    FeagiMessage::AgentConfiguration(AgentEmbodimentConfigurationMessage::accepted(
        vec![IoIndexAssignment {
            direction: "output".to_string(),
            unit: "Servo".to_string(),
            local_index: 0,
            assigned_index: 3,
        }],
        vec!["note".to_string()],
    ))
}

fn refused() -> FeagiMessage {
    FeagiMessage::AgentConfiguration(AgentEmbodimentConfigurationMessage::ConfigurationRefused {
        error_code: "io_area_assigned_to_other_agent".to_string(),
        clashes: vec![ConfigurationClash {
            cortical_id: "abc".to_string(),
            friendly_name: "Area".to_string(),
            owner_agent_uuid: None,
            owner_label: None,
        }],
    })
}

#[test]
fn only_declaring_sessions_get_configuration_results_and_client_exposes_them() {
    let (command, viz_a, viz_b) = (free_port(), free_port(), free_port());
    let url = format!("tcp://127.0.0.1:{command}");
    let mut handler = FeagiAgentHandler::new_with_liveness_config(
        Box::new(DummyAuth {}),
        AgentLivenessConfig::default(),
    );
    handler
        .add_and_start_command_control_server(Box::new(
            FeagiZmqServerRouterProperties::new(&url, &url).expect("router"),
        ))
        .expect("start router");
    for port in [viz_a, viz_b] {
        let viz = format!("tcp://127.0.0.1:{port}");
        handler.add_publisher_server(Box::new(
            FeagiZmqServerPublisherProperties::new(&viz, &viz).expect("publisher"),
        ));
    }

    // A declares the feature; B is a client that does not (default).
    let mut a = CommandControlAgent::new(Box::new(
        FeagiZmqClientRequesterProperties::new(&url).expect("requester"),
    ))
    .with_io_index_assignment(true);
    let mut b = CommandControlAgent::new(Box::new(
        FeagiZmqClientRequesterProperties::new(&url).expect("requester"),
    ));
    let id_a = register(&mut handler, &mut a, &url, "agent-a");
    let id_b = register(&mut handler, &mut b, &url, "agent-b");

    let feature = RegistrationRequest::IO_INDEX_ASSIGNMENT;
    assert!(handler.session_supports(id_a, feature));
    assert!(!handler.session_supports(id_b, feature));

    // Accepted: A gets it, B gets nothing.
    assert!(handler
        .send_configuration_result_to_agent(id_a, accepted())
        .unwrap());
    assert!(!handler
        .send_configuration_result_to_agent(id_b, accepted())
        .unwrap());
    pump(&mut handler, &mut [&mut a, &mut b], 300);
    assert_eq!(a.last_io_assignments().map(|v| v.len()), Some(1));
    assert_eq!(a.last_io_assignments().unwrap()[0].assigned_index, 3);
    assert_eq!(a.last_io_notices(), Some(&["note".to_string()][..]));
    assert_eq!(a.last_configuration_refusal(), None);
    assert_eq!(b.last_io_assignments(), None);

    // Refused: A gets it, B gets nothing; B stays refused (blocked) on the server.
    assert!(handler.mark_session_refused(
        id_b,
        SessionRefusalSummary {
            error_code: "io_area_assigned_to_other_agent".to_string(),
            clash_count: 1,
        }
    ));
    assert!(handler
        .send_configuration_result_to_agent(id_a, refused())
        .unwrap());
    assert!(!handler
        .send_configuration_result_to_agent(id_b, refused())
        .unwrap());
    pump(&mut handler, &mut [&mut a, &mut b], 300);
    let refusal = a.last_configuration_refusal().expect("refusal exposed");
    assert_eq!(refusal.error_code, "io_area_assigned_to_other_agent");
    assert_eq!(refusal.clashes.len(), 1);
    assert_eq!(a.last_io_assignments(), None);
    assert_eq!(b.last_configuration_refusal(), None);
    assert!(
        handler.is_session_refused(id_b),
        "non-declaring session stays blocked"
    );

    // Deregistering clears the declared features.
    a.request_deregistration(Some("test".to_string())).unwrap();
    pump(&mut handler, &mut [&mut a, &mut b], 300);
    assert!(!handler.session_supports(id_a, feature));
}

#[test]
fn assignments_gate_the_session_until_the_client_acknowledges_the_matching_digest() {
    let (command, viz) = (free_port(), free_port());
    let url = format!("tcp://127.0.0.1:{command}");
    let mut handler = FeagiAgentHandler::new_with_liveness_config(
        Box::new(DummyAuth {}),
        AgentLivenessConfig::default(),
    );
    handler
        .add_and_start_command_control_server(Box::new(
            FeagiZmqServerRouterProperties::new(&url, &url).expect("router"),
        ))
        .expect("start router");
    let viz_url = format!("tcp://127.0.0.1:{viz}");
    handler.add_publisher_server(Box::new(
        FeagiZmqServerPublisherProperties::new(&viz_url, &viz_url).expect("publisher"),
    ));
    let mut a = CommandControlAgent::new(Box::new(
        FeagiZmqClientRequesterProperties::new(&url).expect("requester"),
    ))
    .with_io_index_assignment(true);
    let id_a = register(&mut handler, &mut a, &url, "agent-a");

    // Nothing to acknowledge before a ConfigurationAccepted arrived.
    assert!(a.acknowledge_io_assignments().is_err());

    let assignments = vec![IoIndexAssignment {
        direction: "output".to_string(),
        unit: "Servo".to_string(),
        local_index: 0,
        assigned_index: 3,
    }];
    handler.record_reconcile_success(id_a, serde_json::json!({}), &assignments);
    assert!(handler.is_session_gated(id_a));

    // Sent once per digest: the second identical send is skipped.
    let accepted = || {
        FeagiMessage::AgentConfiguration(AgentEmbodimentConfigurationMessage::accepted(
            assignments.clone(),
            vec![],
        ))
    };
    assert!(handler
        .send_configuration_result_to_agent(id_a, accepted())
        .unwrap());
    assert!(!handler
        .send_configuration_result_to_agent(id_a, accepted())
        .unwrap());
    pump(&mut handler, &mut [&mut a], 300);
    assert!(a.last_io_assignment_digest().is_some());

    // A wrong digest keeps the session gated.
    a.send_message(
        FeagiMessage::AgentConfiguration(AgentEmbodimentConfigurationMessage::AssignmentsApplied {
            assignment_digest: "0000000000000000".to_string(),
        }),
        0,
    )
    .unwrap();
    pump(&mut handler, &mut [&mut a], 300);
    assert!(handler.is_session_gated(id_a));

    // The matching digest, sent by the client method, clears it.
    a.acknowledge_io_assignments().unwrap();
    pump(&mut handler, &mut [&mut a], 300);
    assert!(!handler.is_session_gated(id_a));
}
