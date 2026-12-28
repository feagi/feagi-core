//! An agent that only shows what the brain gives, on a brain of its own

use super::*;
use super::super::manual_stimulation::call as post;
use crate::feagi_agent_loop::agent::FeagiAgentError;
use serde_json::{json, Value};

/// A pose and miscellaneous values of an agent that only shows them
fn shown() -> [CorticalUnitSpawnRequest; 2] {
    [MotorUnit::PoseEstimation, MotorUnit::MiscOutput].map(|motor| CorticalUnitSpawnRequest::new(Unit::Motor(motor)))
}

/// Connects, and gives the output areas that were made for the agent
fn connect(agent: &mut FeagiAgent, rest: SocketAddr, before: &Value) -> Vec<String> {
    next_burst(agent);
    let areas = geometry(rest);
    let made: Vec<_> = areas
        .as_object()
        .unwrap()
        .iter()
        .filter(|(id, area)| before.get(id).is_none() && area["cortical_group"] == "OPU")
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(made.len(), 2, "{made:?}");
    made
}

fn geometry(rest: SocketAddr) -> Value {
    call(rest, "GET", "/v1/cortical_area/cortical_area/geometry", None).1
}

fn click(rest: SocketAddr, areas: &[String]) {
    let clicks: serde_json::Map<_, _> = areas.iter().map(|id| (id.clone(), json!([[0, 0, 0]]))).collect();
    let (status, reply) = post(rest, "/v1/agent/manual_stimulation", &json!({"stimulation_payload": clicks}));
    assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
}

fn has_pose(agent: &FeagiAgent) -> bool {
    agent.read_pose(0, 0).is_some_and(|joints| joints.iter().any(Option::is_some))
}

fn has_values(agent: &FeagiAgent) -> bool {
    agent.motor_values(1, 0).is_some_and(|values| values.iter().any(|value| *value != 0.0))
}

/// Clicks, and waits until both are read. Permission to move is never given on the way
fn read_a_click(agent: &mut FeagiAgent, rest: SocketAddr, areas: &[String]) {
    click(rest, areas);
    let (mut posed, mut valued) = (false, false);
    let start = Instant::now();
    while !(posed && valued) {
        next_burst(agent);
        posed |= has_pose(agent);
        valued |= has_values(agent);
        assert!(!agent.allow_motion() && !agent.may_move());
        assert!(start.elapsed() < LIMIT, "pose {posed}, values {valued}");
    }
}

fn assert_nothing_is_read(agent: &FeagiAgent) {
    assert_eq!(agent.read_pose(0, 0), None);
    assert_eq!(agent.motor_values(1, 0), None);
    assert_eq!((agent.changed_channels(0), agent.changed_channels(1)), (None, None));
}

/// A new burst is shown, and nothing of before comes with it
fn assert_nothing_old(agent: &mut FeagiAgent) {
    next_burst(agent);
    assert!(!has_pose(agent), "an old pose");
    assert!(!has_values(agent), "old values");
}

#[test]
fn what_is_shown_ends_with_a_pause() {
    let (zenoh, rest) = (free_address(), free_address());
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
    let before = geometry(rest);
    let mut agent = FeagiAgent::display_only(network(zenoh), test_uuid("shows"), id("shows"), &shown()).unwrap();
    assert_nothing_is_read(&agent);
    let areas = connect(&mut agent, rest, &before);
    assert_eq!(agent.read_pose(0, 0), None, "no command yet");
    read_a_click(&mut agent, rest, &areas);

    assert_eq!(post(rest, "/v1/burst_engine/hold", &Value::Null).0, 200);
    let start = Instant::now();
    while !matches!(agent.next_event(LIMIT), AgentEvent::Paused) {
        assert!(start.elapsed() < LIMIT, "no pause");
    }
    assert_nothing_is_read(&agent);
    assert!(!agent.allow_motion());
    assert_eq!(post(rest, "/v1/burst_engine/resume", &Value::Null).0, 200);
    assert_nothing_old(&mut agent);
    read_a_click(&mut agent, rest, &areas);

    agent.disconnect();
    stop_brain(worker);
}

#[test]
fn what_is_shown_ends_with_the_brain_and_is_new_after_it_is_back() {
    let (zenoh, rest) = (free_address(), free_address());
    let mut agent = FeagiAgent::display_only(network(zenoh), test_uuid("shows-again"), id("shows-again"), &shown()).unwrap();
    for round in 0..2 {
        let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
        let before = geometry(rest);
        let areas = connect(&mut agent, rest, &before);
        assert!(!has_pose(&agent) && !has_values(&agent), "round {round}: old values");
        read_a_click(&mut agent, rest, &areas);

        stop_brain(worker);
        let start = Instant::now();
        while !matches!(agent.next_event(LIMIT), AgentEvent::Lost(_)) {
            assert!(start.elapsed() < LIMIT, "round {round}: no loss");
        }
        assert_nothing_is_read(&agent);
        assert!(!agent.allow_motion());
    }
    agent.disconnect();
}

#[test]
fn an_agent_that_only_shows_takes_nothing_else() {
    let pose = Unit::Motor(MotorUnit::PoseEstimation);
    let refused = |units: &[Unit]| {
        let units: Vec<_> = units.iter().copied().map(CorticalUnitSpawnRequest::new).collect();
        FeagiAgent::display_only(network(free_address()), test_uuid("refused"), id("refused"), &units).err()
    };
    for actuator in [MotorUnit::RotaryMotor, MotorUnit::PositionalServo, MotorUnit::DigitalGpioOutput] {
        assert!(matches!(refused(&[Unit::Motor(actuator)]), Some(FeagiAgentError::NotForDisplay { unit: 0 })));
        assert!(matches!(refused(&[pose, Unit::Motor(actuator)]), Some(FeagiAgentError::NotForDisplay { unit: 1 })));
    }
    let sensor = Unit::Sensor(SensorUnit::Proximity);
    assert!(matches!(refused(&[pose, sensor]), Some(FeagiAgentError::NotForDisplay { unit: 1 })));
    assert!(matches!(refused(&[]), Some(FeagiAgentError::Units(_))));
}
