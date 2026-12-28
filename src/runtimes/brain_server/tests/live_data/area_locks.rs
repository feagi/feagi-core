//! An area can't be deleted while an agent uses it, and can be as soon as none does, however the registration ended

use super::*;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use crate::feagi_agent_loop::frames::BrainState;
use crate::feagi_agent_loop::keys::registration_key;
use crate::feagi_agent_loop::registration::{AgentRegistrationRequest, StimulatedAreas};
use crate::feagi_agent_loop::registry::MAX_AGENTS;
use serde_json::{json, Value};
use std::io::{Read, Write};

/// Longer than a registration takes to end, so that an area that is free after it was never locked for good
const STAYS_LOCKED_FOR: Duration = Duration::from_millis(500);

pub struct Brain {
    pub zenoh: SocketAddr,
    rest: SocketAddr,
    worker: DesignerBrainServerWorker,
}

impl Brain {
    fn start() -> Self {
        Self::start_with_genome(sensor_to_motor_genome(BURSTS_PER_SECOND))
    }

    pub fn start_with_genome(genome: GenomeStorageLiteOrFull<Fiq>) -> Self {
        let (zenoh, rest) = (free_address(), free_address());
        let worker = start_brain_with_genome(zenoh, rest, genome);
        Self { zenoh, rest, worker }
    }

    pub fn stop(self) {
        stop_brain(self.worker);
    }

    /// The status and the body of the reply
    pub fn call(&self, method: &str, path: &str, body: impl AsRef<[u8]>) -> (u16, String) {
        let body = body.as_ref();
        let mut stream = TcpStream::connect(self.rest).expect("the server accepts connections");
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a status line");
        let body = response.split_once("\r\n\r\n").map(|(_, body)| body.trim().to_owned());
        (status, body.unwrap_or_default())
    }

    /// One area of the sensor or of the motor, by the type REST gives for it
    fn area_of_type(&self, cortical_type: &str) -> String {
        let (status, body) = self.call("GET", "/v1/cortical_area/cortical_area/geometry", "");
        assert_eq!(status, 200, "{body}");
        let areas: serde_json::Map<String, Value> = serde_json::from_str(&body).unwrap();
        let found = areas.iter().find(|(_, area)| area["cortical_group"] == cortical_type);
        found.unwrap_or_else(|| panic!("no {cortical_type} in {body}")).0.clone()
    }

    pub fn sensor(&self) -> String {
        self.area_of_type("IPU")
    }

    pub fn motor(&self) -> String {
        self.area_of_type("OPU")
    }

    /// If it was free. Any other refusal than that an agent uses it is an error
    fn try_delete(&self, area: &str) -> bool {
        let (status, body) = self.call("DELETE", "/v1/cortical_area/cortical_area", &json!({ "cortical_id": area }).to_string());
        assert!(status == 200 || status == 409, "{status} {body}");
        status == 200
    }

    fn assert_stays_locked(&self, area: &str) {
        let start = Instant::now();
        while start.elapsed() < STAYS_LOCKED_FOR {
            assert!(!self.try_delete(area), "deleted after {:?}, though it is used", start.elapsed());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn assert_gets_free(&self, area: &str) {
        let start = Instant::now();
        while !self.try_delete(area) {
            // An agent that left is kept for the lease
            assert!(start.elapsed() < Duration::from_secs(15), "still locked");
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("free after {:.1?}", start.elapsed());
    }
}

#[cfg(feature = "old-formats")]
#[test]
fn areas_are_free_once_their_agent_stopped() {
    let brain = Brain::start();
    let (sensor, motor) = (brain.sensor(), brain.motor());
    let mut agent = new_agent(brain.zenoh, "stops");
    next_burst(&mut agent);
    brain.assert_stays_locked(&sensor);
    brain.assert_stays_locked(&motor);
    agent.disconnect();
    brain.assert_gets_free(&sensor);
    brain.assert_gets_free(&motor);
    brain.stop();
}

/// A node that registers again takes its own place while it stays connected
#[cfg(feature = "old-formats")]
#[test]
fn a_second_registration_of_a_node_replaces_the_first() {
    let brain = Brain::start();
    let (sensor, motor) = (brain.sensor(), brain.motor());
    let mut first = connection(brain.zenoh, "again", &[proximity(), count_motor()]).unwrap();
    brain.assert_stays_locked(&sensor);
    // So that no waiting frame takes the room of the one that tells it
    while first.read_next(|_, _| ()).unwrap().is_some() {}
    first.register_again(test_uuid("again"), &[count_motor()]).unwrap();
    let start = Instant::now();
    while first.read_next(|header, _| header.state).unwrap() != Some(BrainState::Replaced) {
        assert!(start.elapsed() < LIMIT, "not told");
        std::thread::sleep(Duration::from_millis(1));
    }
    // The first registration's sensor, while the node is still there
    brain.assert_gets_free(&sensor);
    brain.assert_stays_locked(&motor);
    first.close();
    brain.assert_gets_free(&motor);
    brain.stop();
}

/// As when the program of the agent crashes, or its computer is switched off
#[cfg(feature = "old-formats")]
#[test]
fn areas_are_free_once_the_link_of_their_agent_broke() {
    let brain = Brain::start();
    let sensor = brain.sensor();
    let relay = Relay::start(brain.zenoh);
    let mut agent = new_agent(relay.address, "breaks");
    next_burst(&mut agent);
    brain.assert_stays_locked(&sensor);
    relay.cut();
    brain.assert_gets_free(&sensor);

    // It comes back, and is told what it lost for as long as it asks
    relay.mend();
    let start = Instant::now();
    loop {
        match agent.next_event(LIMIT) {
            AgentEvent::NotConnected(ConnectionError::Refused(refusal)) => {
                break assert_eq!(refusal, RegistrationRefusal::AreaMissing { unit: 0, area: 0 });
            }
            other => assert!(start.elapsed() < LIMIT, "{other:?} instead of the refusal"),
        }
    }
    agent.disconnect();
    brain.stop();
}

#[cfg(feature = "old-formats")]
#[test]
fn an_area_stays_locked_until_the_last_agent_left() {
    let brain = Brain::start();
    let (sensor, motor) = (brain.sensor(), brain.motor());
    let mut both = new_agent(brain.zenoh, "both");
    let mut watching = FeagiAgent::new(network(brain.zenoh), test_uuid("watching"), id("watching"), &[count_motor()], SafeStop::LeftToController).unwrap();
    next_burst(&mut both);
    next_burst(&mut watching);
    both.disconnect();
    // Only this one had the sensor, so its registration has ended once that is free
    brain.assert_gets_free(&sensor);
    brain.assert_stays_locked(&motor);
    next_burst(&mut watching);
    watching.disconnect();
    brain.assert_gets_free(&motor);
    brain.stop();
}

#[cfg(feature = "old-formats")]
#[test]
fn a_replaced_agent_only_leaves_what_the_new_one_does_not_use() {
    let brain = Brain::start();
    let (sensor, motor) = (brain.sensor(), brain.motor());
    let mut first = new_agent(brain.zenoh, "same");
    next_burst(&mut first);
    first.disconnect();
    let mut second = FeagiAgent::new(network(brain.zenoh), test_uuid("same"), id("same"), &[count_motor()], SafeStop::LeftToController).unwrap();
    // Once the brain saw that the first left
    let start = Instant::now();
    while !matches!(second.next_event(LIMIT), AgentEvent::Connected { .. }) {
        assert!(start.elapsed() < LIMIT, "still refused");
    }
    brain.assert_gets_free(&sensor);
    brain.assert_stays_locked(&motor);
    second.disconnect();
    brain.assert_gets_free(&motor);
    brain.stop();
}

/// A registration that is refused after its areas were found
#[test]
fn an_agent_too_many_locks_nothing() {
    let brain = Brain::start();
    let sensor = brain.sensor();
    let (mut worker, ()) = ZenohWorkerBuilder::new(network(brain.zenoh), FeagiNodeFlags::new())
        .build_worker(&FeagiStdThreadSpawner, None)
        .unwrap();
    let brain_node = {
        let nodes = block_on_thread(worker.find_nodes(LIMIT, 4)).unwrap();
        let mut brains = std::iter::from_fn(|| block_on_thread(FeagiChannelReceiver::async_recv(&nodes)).ok()?.into_inner());
        let is_brain = |roles: crate::feagi_interop::node::feagi_role::FeagiRoles| {
            roles.get_role(crate::feagi_interop::node::feagi_role::FeagiRole::FeagiBrainEmbodimentEndpoint)
        };
        brains.find(|node| is_brain(node.flags.get_roles())).expect("the brain is there").node_id
    };
    let mut register = |number: usize, unit: CorticalUnitSpawnRequest| {
        let mut node = [7; 8];
        node[0] = number as u8;
        let units = heapless::Vec::from_slice(&[unit]).unwrap();
        let request = AgentRegistrationRequest::new(test_uuid(&number.to_string()), id(&number.to_string()), FeagiNodeID::from_id_bytes(node), units, StimulatedAreas::new());
        let mut buffer = [0; 1024];
        let payload = request.write(&mut buffer).unwrap().to_vec();
        let key = registration_key(brain_node).as_str().to_owned();
        let replies = block_on_thread(worker.query(key, payload, Duration::from_secs(5), 4)).unwrap();
        while let Ok(item) = block_on_thread(FeagiChannelReceiver::async_recv(&replies)) {
            if let Some(ZenohQueryReply::Sample(sample)) = item.into_inner() {
                return postcard::from_bytes::<AgentRegistrationReply>(&sample.payload).unwrap();
            }
        }
        panic!("no reply to registration {number}");
    };
    for number in 0..MAX_AGENTS {
        assert!(matches!(register(number, count_motor()), AgentRegistrationReply::Accepted(_)));
    }
    assert_eq!(
        register(MAX_AGENTS, proximity()),
        AgentRegistrationReply::Refused(RegistrationRefusal::TooManyAgents)
    );
    brain.assert_gets_free(&sensor);
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
    brain.stop();
}

#[cfg(feature = "old-formats")]
#[test]
fn a_stimulated_area_is_locked_until_the_agent_left() {
    let brain = Brain::start();
    let sensor = brain.sensor();
    let id = CorticalIdentifier::from(CorticalIdentifierBase64::try_from(sensor.as_str()).unwrap());
    let agent = stimulating_connection(brain.zenoh, "stimulates", &[], &[id.to_bytes()]).unwrap();
    brain.assert_stays_locked(&sensor);
    agent.close();
    brain.assert_gets_free(&sensor);
    brain.stop();
}

//region Two programs for one sensor

fn sensor_in_use(unit: u8) -> RegistrationRefusal {
    RegistrationRefusal::SensorInUse {
        unit,
        area: 0,
        used_by: Some(id("first")),
    }
}

#[cfg(feature = "old-formats")]
#[test]
fn a_second_program_for_a_sensor_is_refused_and_harms_nothing() {
    let brain = Brain::start();
    let (sensor, motor) = (brain.sensor(), brain.motor());
    let mut first = new_agent(brain.zenoh, "first");
    next_burst(&mut first);
    let refused = |units: &[CorticalUnitSpawnRequest]| match connection(brain.zenoh, "second", units) {
        Err(ConnectionError::Refused(refusal)) => refusal,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted"),
    };
    assert_eq!(refused(&[proximity()]), sensor_in_use(0));
    // The motor alone would be fine, but nothing is registered by half
    assert_eq!(refused(&[count_motor(), proximity()]), sensor_in_use(1));
    assert_eq!(
        sensor_in_use(1).to_string(),
        "Area 0 of unit 1 is a sensor that already gets its values from the agent \"first\". Disconnect that agent first"
    );

    // A connection lost in between would show here
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        next_burst(&mut first);
    }
    check_values(&mut first, &round_values(0));

    // What was refused holds nothing
    first.disconnect();
    brain.assert_gets_free(&sensor);
    brain.assert_gets_free(&motor);
    brain.stop();
}

/// Waits until the agent is refused as the sensor is in use
fn wait_until_refused(agent: &mut FeagiAgent) {
    match agent.next_event(LIMIT) {
        AgentEvent::NotConnected(ConnectionError::Refused(refusal)) => assert_eq!(refusal, sensor_in_use(0)),
        other => panic!("{other:?} instead of the refusal"),
    }
}

/// Without doing anything for it
fn wait_until_connected(agent: &mut FeagiAgent) {
    let start = Instant::now();
    while !matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }) {
        assert!(start.elapsed() < LIMIT, "still refused");
    }
    next_burst(agent);
    check_values(agent, &round_values(0));
}

#[test]
fn the_second_program_gets_the_sensor_once_the_first_stopped() {
    let brain = Brain::start();
    let mut first = new_agent(brain.zenoh, "first");
    next_burst(&mut first);
    let mut second = new_agent(brain.zenoh, "second");
    wait_until_refused(&mut second);
    first.disconnect();
    wait_until_connected(&mut second);
    second.disconnect();
    brain.stop();
}

#[test]
fn the_second_program_gets_the_sensor_once_the_link_of_the_first_broke() {
    let brain = Brain::start();
    let relay = Relay::start(brain.zenoh);
    let mut first = new_agent(relay.address, "first");
    next_burst(&mut first);
    let mut second = new_agent(brain.zenoh, "second");
    wait_until_refused(&mut second);
    relay.cut();
    wait_until_connected(&mut second);
    first.disconnect();
    second.disconnect();
    brain.stop();
}

//endregion
