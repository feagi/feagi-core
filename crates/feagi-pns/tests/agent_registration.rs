//! An agent finding a brain over websocket on localhost, registering, then streaming both ways

#![cfg(feature = "std")]

use core::time::Duration;
use std::net::SocketAddr;
use std::time::Instant;

use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_genome::basis::cortical_area::motor::binary_emitter::CSTMotorBinaryEmitter;
use feagi_genome::basis::cortical_area::sensor::image::CSTSensorImage;
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::basis::cortical_unit::simple_vision::{VisionColorEncoding, CorticalUnitSimpleVisionParameters};
use feagi_genome::basis::cortical_unit::{CorticalUnitInitParametersEnum, CorticalUnitSpawnRequest};
use feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_interop::transport::zenoh::zenoh_worker_builder::{ZenohWorkerBuilder, ZenohWorkerRequests};
use feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohReceiver, ZenohSample};
use feagi_pns::agent::FeagiAgentBuilder;
use feagi_pns::brain_registration::BrainRegistrationRouter;
use feagi_pns::registration::{AgentRegistrationReply, AgentRegistrationResponse, CorticalAreaStreamKey, FeagiAgentIdentifier};
use zenoh::Wait;

const STREAM_TIMEOUT: Duration = Duration::from_secs(5);

fn free_address() -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    listener.local_addr().expect("ephemeral port address")
}

fn brain_flags() -> FeagiNodeFlags {
    let mut roles = FeagiRoles::new();
    roles.set_role(FeagiRole::FeagiBrainEmbodimentEndpoint, true);
    let mut flags = FeagiNodeFlags::new();
    flags.set_roles(roles);
    flags
}

fn camera() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(
        1,
        CorticalUnitInitParametersEnum::SimpleVision(CorticalUnitSimpleVisionParameters::new(64, 64, VisionColorEncoding::RGB)),
    )
}

fn stream(cortical_identifier: CorticalIdentifier, key: String) -> CorticalAreaStreamKey {
    CorticalAreaStreamKey { cortical_identifier, key }
}

/// Publishes with `publish` until `receiver` gets a sample, as subscriptions take a moment to reach
/// the publisher
fn publish_until_received(publish: impl Fn(), receiver: &ZenohReceiver<ZenohSample>) -> ZenohSample {
    let start = Instant::now();
    while start.elapsed() < STREAM_TIMEOUT {
        publish();
        std::thread::sleep(Duration::from_millis(50));
        if let Ok(item) = receiver.try_recv() {
            return item.into_inner().expect("received items hold a sample");
        }
    }
    panic!("nothing was received within {STREAM_TIMEOUT:?}");
}

#[test]
fn agent_registers_with_the_first_brain_and_streams() {
    let address = free_address();

    let mut brain_configuration = ZenohConfigurationBuilder::new();
    brain_configuration.set_ws_server_bind(address);
    let brain_builder = ZenohWorkerBuilder::new(brain_configuration.build().unwrap(), brain_flags());
    let brain_id = brain_builder.feagi_node_id();
    let (mut brain, ()) = brain_builder.build_worker(&FeagiStdThreadSpawner, None).expect("brain worker starts");
    let router = block_on_thread(BrainRegistrationRouter::declare(&mut brain, brain_id, 4)).expect("registration queryable");

    let sensory_id = CSTSensorImage::wrap_cortical_identifier_from_bytes([1, 2, 3, 4, 5, 6]).expect("sensory identifier");
    let motor_id = CSTMotorBinaryEmitter::wrap_cortical_identifier_from_bytes([6, 5, 4, 3, 2, 1]).expect("motor identifier");
    let routing = std::thread::spawn(move || {
        block_on_thread(router.route_next(|request| {
            assert_eq!(request.agent_id.as_str(), "test_agent");
            assert_eq!(request.cortical_units.len(), 1);
            AgentRegistrationReply::Accepted(AgentRegistrationResponse {
                sensory_publish: vec![stream(sensory_id, "feagi/test/sensory/camera".to_string())],
                motor_subscribe: vec![stream(motor_id, "feagi/test/motor/emitter".to_string())],
            })
        }))
        .expect("registration is routed");
    });

    let mut agent_configuration = ZenohConfigurationBuilder::new();
    agent_configuration.set_ws_client_target(address);
    let mut agent = FeagiAgentBuilder::new(agent_configuration.build().unwrap(), FeagiAgentIdentifier::try_new("test_agent").unwrap())
        .build()
        .expect("agent connects");

    block_on_thread(async {
        let found = agent.find_first_brain(Duration::from_secs(2)).await.expect("brain is found");
        assert_eq!(found, brain_id);

        let response = agent.register(found, vec![camera()], Duration::from_secs(5)).await.expect("registration accepted");
        assert_eq!(response.sensory_publish, vec![stream(sensory_id, "feagi/test/sensory/camera".to_string())]);
        assert_eq!(response.motor_subscribe, vec![stream(motor_id, "feagi/test/motor/emitter".to_string())]);

        // Sensory, agent to brain
        let brain_sensory = brain.declare_subscriber(response.sensory_publish[0].key.clone(), 16).await.expect("brain subscribes");
        let agent_sensory = agent.declare_sensory_publisher(&response.sensory_publish[0]).await.expect("agent publisher");
        let sample = publish_until_received(|| agent_sensory.put(vec![1, 2, 3]).wait().expect("put"), &brain_sensory);
        assert_eq!(sample.payload, vec![1, 2, 3]);

        // Motor, brain to agent
        let agent_motor = agent.subscribe_motor(&response.motor_subscribe[0], 16).await.expect("agent subscribes");
        let brain_motor = brain.declare_publisher(response.motor_subscribe[0].key.clone()).await.expect("brain publisher");
        let sample = publish_until_received(|| brain_motor.put(vec![9]).wait().expect("put"), &agent_motor);
        assert_eq!(sample.payload, vec![9]);

        drop(agent_sensory);
        drop(brain_motor);
        agent.stop().await.expect("agent stops");
        brain.stop().await.expect("brain stops");
    });

    routing.join().expect("routing thread");
    brain.join().expect("brain worker exits");
}

#[test]
fn no_brain_is_found_without_one() {
    let address = free_address();

    let mut server_configuration = ZenohConfigurationBuilder::new();
    server_configuration.set_ws_server_bind(address);
    let (mut server, ()) = ZenohWorkerBuilder::new(server_configuration.build().unwrap(), FeagiNodeFlags::new())
        .build_worker(&FeagiStdThreadSpawner, None)
        .expect("server starts");

    let mut agent_configuration = ZenohConfigurationBuilder::new();
    agent_configuration.set_ws_client_target(address);
    let mut agent = FeagiAgentBuilder::new(agent_configuration.build().unwrap(), FeagiAgentIdentifier::try_new("lonely").unwrap())
        .build()
        .expect("agent connects");

    block_on_thread(async {
        assert!(agent.find_first_brain(Duration::from_millis(500)).await.is_err());
        agent.stop().await.expect("agent stops");
        server.stop().await.expect("server stops");
    });
    server.join().expect("server exits");
}
