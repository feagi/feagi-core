//! End to end `io_index_assignment`: the client declares the feature, receives the unit indexes
//! FEAGI assigned (computed by the real allocator), bakes them into its encoders, acknowledges,
//! and the sensor frame it then sends carries the assigned cortical id. A second agent with a
//! different UUID and the same local index gets a different index; a legacy client (no UUID, no
//! feature) is unchanged. Real ZMQ loopback sockets, server on its own thread.

#![cfg(all(
    feature = "agent-server",
    feature = "agent-client",
    feature = "agent-client-asynchelper-tokio",
    feature = "agent-transport-zmq"
))]

use std::collections::{BTreeMap, BTreeSet};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};

use feagi_agent::clients::async_helpers::tokio_generic_implementations::{
    TokioDriverConfig, TokioEmbodimentAgent,
};
use feagi_agent::clients::SessionTimingConfig;
use feagi_agent::command_and_control::agent_embodiment_configuration_message::{
    AgentEmbodimentConfigurationMessage, IoIndexAssignment,
};
use feagi_agent::command_and_control::FeagiMessage;
use feagi_agent::server::auth::DummyAuth;
use feagi_agent::server::{AgentLivenessConfig, FeagiAgentHandler};
use feagi_agent::{AgentCapabilities, AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::{
    FeagiZmqClientRequesterProperties, FeagiZmqServerPublisherProperties,
    FeagiZmqServerPullerProperties, FeagiZmqServerRouterProperties,
};
use feagi_io::AgentID;
use feagi_sensorimotor::data_types::Percentage;
use feagi_sensorimotor::wrapped_io_data::WrappedIOData;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalChannelCount, CorticalChannelIndex, CorticalUnitIndex, NeuronDepth,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, PercentageNeuronPositioning,
};
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::io_plates::{
    allocate_unit_indexes, DeclaredIoSubArea, DeclaredIoUnit, ExistingIoArea,
};
use feagi_structures::genomic::SensoryCorticalUnit;
use feagi_structures::neuron_voxels::xyzp::CorticalMappedXYZPNeuronVoxels;

const STEP: Duration = Duration::from_millis(2);
const WAIT_LIMIT: Duration = Duration::from_secs(5);

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

fn infrared_id(index: u16) -> CorticalID {
    SensoryCorticalUnit::get_cortical_ids_array_for_infrared_with_parameters(
        FrameChangeHandling::Absolute,
        PercentageNeuronPositioning::Linear,
        CorticalUnitIndex::from(index),
    )[0]
}

type ServerJob = Box<dyn FnOnce(&mut FeagiAgentHandler) + Send>;

/// A FEAGI-side handler on its own thread. Every sensory frame it accepts (not gated) is decoded
/// and sent out on `frames`.
struct Server {
    command_url: String,
    jobs: Sender<ServerJob>,
    frames: Receiver<CorticalMappedXYZPNeuronVoxels>,
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Self {
        let command = free_port();
        // One sensory puller and one motor publisher per agent that may register.
        let data_ports: Vec<(u16, u16)> = (0..3).map(|_| (free_port(), free_port())).collect();
        let command_url = format!("tcp://127.0.0.1:{command}");
        let (jobs, job_rx) = channel::<ServerJob>();
        let (stop, stop_rx) = channel::<()>();
        let (frame_tx, frames) = channel();
        let url = command_url.clone();
        let thread = std::thread::spawn(move || {
            let mut handler = FeagiAgentHandler::new_with_liveness_config(
                Box::new(DummyAuth {}),
                AgentLivenessConfig {
                    heartbeat_timeout: Duration::from_secs(60),
                    stale_check_interval: Duration::from_millis(100),
                },
            );
            handler
                .add_and_start_command_control_server(Box::new(
                    FeagiZmqServerRouterProperties::new(&url, &url).expect("router"),
                ))
                .expect("start router");
            for (sensory, motor) in data_ports {
                let s = format!("tcp://127.0.0.1:{sensory}");
                handler.add_puller_server(Box::new(
                    FeagiZmqServerPullerProperties::new(&s, &s).expect("puller"),
                ));
                let m = format!("tcp://127.0.0.1:{motor}");
                handler.add_publisher_server(Box::new(
                    FeagiZmqServerPublisherProperties::new(&m, &m).expect("publisher"),
                ));
            }
            loop {
                if stop_rx.try_recv().is_ok() {
                    return;
                }
                while let Ok(job) = job_rx.try_recv() {
                    job(&mut handler);
                }
                handler.poll_command_and_control().expect("server poll");
                if let Ok(Some(container)) = handler.poll_agent_sensors() {
                    let mut neurons = CorticalMappedXYZPNeuronVoxels::new();
                    if container
                        .try_update_struct_from_first_found_struct_of_type(&mut neurons)
                        .unwrap_or(false)
                    {
                        let _ = frame_tx.send(neurons);
                    }
                }
                let _ = handler.poll_agent_motors();
                sleep(STEP);
            }
        });
        Self {
            command_url,
            jobs,
            frames,
            stop,
            thread: Some(thread),
        }
    }

    fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut FeagiAgentHandler) -> T + Send + 'static,
    ) -> T {
        let (tx, rx) = channel();
        self.jobs
            .send(Box::new(move |h| {
                let _ = tx.send(f(h));
            }))
            .expect("server thread alive");
        rx.recv_timeout(WAIT_LIMIT).expect("server answered")
    }

    fn drain_frames(&self) {
        while self.frames.try_recv().is_ok() {}
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn new_agent(server: &Server) -> TokioEmbodimentAgent {
    TokioEmbodimentAgent::new_unconnected(
        Box::new(FeagiZmqClientRequesterProperties::new(&server.command_url).expect("requester")),
        AgentDescriptor::new("neuraville", "assign-test", 1).expect("descriptor"),
        AuthToken::new([0u8; 32]),
        vec![
            AgentCapabilities::SendSensorData,
            AgentCapabilities::ReceiveMotorData,
        ],
        TokioDriverConfig {
            poll_interval: STEP,
            timing: SessionTimingConfig {
                heartbeat_interval_ms: 20,
                registration_deadline_ms: Some(2_000),
            },
            sensory_rate_negotiation: None,
        },
    )
}

/// One infrared sensor at local index 0.
fn register_infrared(agent: &TokioEmbodimentAgent) {
    agent
        .get_embodiment()
        .get_sensor_cache()
        .infrared_register(
            CorticalUnitIndex::from(0u16),
            CorticalChannelCount::new(1).unwrap(),
            FrameChangeHandling::Absolute,
            NeuronDepth::new(10).unwrap(),
            PercentageNeuronPositioning::Linear,
        )
        .expect("register infrared");
}

fn only_session(h: &FeagiAgentHandler, uuid: uuid::Uuid) -> AgentID {
    *h.get_all_registered_agents()
        .keys()
        .find(|id| h.agent_uuid_for_session(**id) == Some(uuid))
        .expect("session of that uuid")
}

/// What FEAGI does after a reconcile: allocate with the real allocator, store the registration,
/// gate the session and send `ConfigurationAccepted`. `taken` lists indexes of infrared areas
/// that already sit on plates.
fn feagi_assigns(server: &Server, uuid: uuid::Uuid, taken: Vec<u16>) -> Vec<IoIndexAssignment> {
    server.ask(move |h| {
        let id = only_session(h, uuid);
        let declared = DeclaredIoUnit {
            is_input: true,
            unit_key: "Infrared".to_string(),
            local_index: 0,
            sub_areas: vec![DeclaredIoSubArea {
                cortical_id: infrared_id(0),
                dimensions: (1, 1, 10),
            }],
        };
        let existing: Vec<ExistingIoArea> = taken
            .iter()
            .map(|index| ExistingIoArea {
                cortical_id: infrared_id(*index),
                dimensions: (1, 1, 10),
                on_plate: true,
                in_use: true,
            })
            .collect();
        let allocation =
            allocate_unit_indexes(&BTreeMap::new(), std::slice::from_ref(&declared), &existing)
                .unwrap();
        let keys: BTreeSet<String> = [declared.key()].into_iter().collect();
        let assignments = IoIndexAssignment::from_index_map(&allocation.index_map, &keys);
        h.record_reconcile_success(id, serde_json::json!({}), &assignments);
        h.send_configuration_result_to_agent(
            id,
            FeagiMessage::AgentConfiguration(AgentEmbodimentConfigurationMessage::accepted(
                assignments.clone(),
                allocation.notices,
            )),
        )
        .unwrap();
        assignments
    })
}

fn tick_until(
    agent: &mut TokioEmbodimentAgent,
    what: &str,
    mut done: impl FnMut(&TokioEmbodimentAgent) -> bool,
) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !done(agent) {
        agent.tick().expect("tick");
        assert!(Instant::now() < deadline, "timed out: {what}");
        sleep(STEP);
    }
}

fn send_value(agent: &mut TokioEmbodimentAgent) {
    agent
        .get_embodiment()
        .get_sensor_cache()
        .infrared_write(
            CorticalUnitIndex::from(0u16),
            CorticalChannelIndex::from(0u32),
            WrappedIOData::Percentage(Percentage::new_from_0_1(0.8).unwrap()),
        )
        .unwrap();
    agent.send_stored_sensor_data().expect("send sensors");
}

/// Wait for a frame and report which of the two infrared indexes carried neurons.
fn frame_carries(server: &Server, indexes: [u16; 2]) -> [bool; 2] {
    let neurons = server
        .frames
        .recv_timeout(WAIT_LIMIT)
        .expect("a sensory frame");
    let fired = |index: u16| {
        neurons
            .get_neurons_of(&infrared_id(index))
            .is_some_and(|arrays| !arrays.is_empty())
    };
    [fired(indexes[0]), fired(indexes[1])]
}

#[test]
fn assigned_index_is_baked_acknowledged_and_used_on_the_wire() {
    let server = Server::start();
    let uuid_a = uuid::Uuid::now_v7();
    let uuid_b = uuid::Uuid::now_v7();

    // Agent A: index 0 is already on another plate, so FEAGI assigns 1.
    let mut a = new_agent(&server)
        .with_agent_uuid(uuid_a)
        .unwrap()
        .with_io_index_assignment(true);
    register_infrared(&a);
    a.connect_and_register_spin().expect("register a");
    let assigned_a = feagi_assigns(&server, uuid_a, vec![0]);
    assert_eq!(assigned_a.len(), 1);
    assert_eq!(assigned_a[0].local_index, 0);
    assert_eq!(assigned_a[0].assigned_index, 1);
    let id_a = server.ask(move |h| only_session(h, uuid_a));
    assert!(
        server.ask(move |h| h.is_session_gated(id_a)),
        "gated until ack"
    );

    // The client applies and acknowledges on its own, from tick().
    tick_until(&mut a, "assignments applied", |a| {
        !a.applied_io_assignments().is_empty()
    });
    assert_eq!(a.applied_io_assignments()[0].assigned_index, 1);
    let deadline = Instant::now() + WAIT_LIMIT;
    while server.ask(move |h| h.is_session_gated(id_a)) {
        a.tick().expect("tick");
        assert!(Instant::now() < deadline, "session stayed gated after ack");
        sleep(STEP);
    }

    // The frame carries the assigned index, not the local one; the cache key stays local.
    server.drain_frames();
    send_value(&mut a);
    assert_eq!(frame_carries(&server, [0, 1]), [false, true]);
    let declared = a
        .get_embodiment()
        .export_device_registrations_as_config_json()
        .unwrap()
        .to_string();
    assert!(
        declared.contains("\"cortical_unit_index\":0"),
        "declared stays local"
    );

    // Agent B: different UUID, same local index 0, gets a different index (0 and 1 taken -> 2).
    let mut b = new_agent(&server)
        .with_agent_uuid(uuid_b)
        .unwrap()
        .with_io_index_assignment(true);
    register_infrared(&b);
    b.connect_and_register_spin().expect("register b");
    let assigned_b = feagi_assigns(&server, uuid_b, vec![0, 1]);
    assert_eq!(assigned_b[0].assigned_index, 2);
    assert_ne!(assigned_b[0].assigned_index, assigned_a[0].assigned_index);
    tick_until(&mut b, "b applied", |b| {
        !b.applied_io_assignments().is_empty()
    });
    let id_b = server.ask(move |h| only_session(h, uuid_b));
    let deadline = Instant::now() + WAIT_LIMIT;
    while server.ask(move |h| h.is_session_gated(id_b)) {
        b.tick().expect("tick");
        assert!(Instant::now() < deadline, "b stayed gated after ack");
        sleep(STEP);
    }
    server.drain_frames();
    send_value(&mut b);
    assert_eq!(frame_carries(&server, [0, 2]), [false, true]);
}

#[test]
fn legacy_client_without_uuid_or_feature_is_unchanged() {
    let server = Server::start();
    let mut legacy = new_agent(&server);
    register_infrared(&legacy);
    legacy.connect_and_register_spin().expect("register legacy");
    let (supports, uuid) = server.ask(|h| {
        let id = *h.get_all_registered_agents().keys().next().unwrap();
        (
            h.session_supports(id, "io_index_assignment"),
            h.agent_uuid_for_session(id),
        )
    });
    assert!(!supports);
    assert_eq!(uuid, None);
    for _ in 0..20 {
        legacy.tick().expect("tick");
        sleep(STEP);
    }
    assert!(legacy.applied_io_assignments().is_empty());
    assert_eq!(legacy.last_io_assignment_digest(), None);
    server.drain_frames();
    send_value(&mut legacy);
    assert_eq!(frame_carries(&server, [0, 1]), [true, false]);
}
