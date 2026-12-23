//! A program outside the core connects an agent, naming nothing but `feagi_core::agent`
#![cfg(feature = "runtime_feagi_design_server")]

#[path = "live_data/genome.rs"]
mod genome;

use core::net::SocketAddr;
use core::time::Duration;
use std::net::TcpListener;
use std::time::Instant;

use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_core::agent::{AgentEvent, CorticalUnitSpawnRequest, FeagiAgent, FeagiAgentIdentifier, SafeStop, SensorUnit, Unit, ZenohConfigurationBuilder};
use feagi_core::runtimes::brain_server::designer_brain_server::DesignerBrainServerWorkerBuilder;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr()).expect("a free port")
}

#[test]
fn an_agent_connects_and_the_brain_uses_its_value() {
    let zenoh = free_address();
    let mut brain_zenoh = ZenohConfigurationBuilder::new();
    brain_zenoh.set_ws_server_bind(zenoh);
    let brain = DesignerBrainServerWorkerBuilder {
        rest_server_socket: free_address(),
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: brain_zenoh.build().expect("the brain's settings"),
        initial_genome: genome::sensor_to_motor_genome(30.0),
        run_seed: 0,
        auto_create_missing_cortical_areas: false,
    };
    let (_brain, ()) = brain.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain starts");

    let mut agent_zenoh = ZenohConfigurationBuilder::new();
    agent_zenoh.set_ws_client_target(zenoh);
    let units = [CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity))
        .with_channel_size(0, [1, 1, genome::DEPTH])
        .expect("a size the unit allows")];
    let name = FeagiAgentIdentifier::try_new("outer_test").expect("a short name");
    let mut agent = FeagiAgent::new(agent_zenoh.build().expect("the agent's settings"), name, &units, SafeStop::LeftToController).expect("an agent");

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut sent = None;
    loop {
        assert!(Instant::now() < deadline, "the brain did not use the value in time");
        match agent.next_event(Duration::from_millis(200)) {
            AgentEvent::Burst(report) => {
                assert_eq!(report.refused, None);
                match sent {
                    None => {
                        agent.set_sensor(0, 0, 0, &[0.5]).expect("a value the sensor takes");
                        sent = agent.send();
                    }
                    Some(frame) if report.newest_sensor_frame.is_some_and(|used| used >= frame) => break,
                    Some(_) => {}
                }
            }
            AgentEvent::NotConnected(error) => panic!("not connected: {error}"),
            _ => {}
        }
    }
    agent.stop();
}
