//! The motor limits through the agent library, against a brain

use super::area_locks::Brain;
use super::genome::connected_genome;
use super::*;
use core::num::NonZeroU16;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;

fn positional_servo() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))
        .with_channel_size(0, [1, 1, DEPTH])
        .expect("a servo has an area 0")
}

/// The units of the body, by their places in the list the agent is made with
const TARGET: usize = 0;
const STEPS: usize = 1;
const SERVO_UNIT: usize = 2;
/// The servo's areas, by their places in the list of all areas of all units
const TARGET_AREA: usize = 2;
const STEP_AREA: usize = 3;
/// The channels of the step sensor, one per column of the incremental area
const FORWARD: u16 = 0;
const BACKWARD: u16 = 1;

struct Body {
    brain: Brain,
    agent: FeagiAgent,
}

fn units() -> [CorticalUnitSpawnRequest; 3] {
    let two = NonZeroU16::new(2).unwrap();
    [
        proximity(),
        proximity().with_group(1).with_channels(two),
        positional_servo()
            .with_channel_size(1, [2, 1, DEPTH])
            .expect("a servo has an incremental area"),
    ]
}

fn start_brain_of_the_body(zenoh: SocketAddr) -> DesignerBrainServerWorker {
    let genome = connected_genome(BURSTS_PER_SECOND, &units(), &[(0, TARGET_AREA), (1, STEP_AREA)]);
    start_brain_with_genome(zenoh, free_address(), genome)
}

impl Body {
    fn new() -> Self {
        let brain = Brain::start_with_genome(connected_genome(BURSTS_PER_SECOND, &units(), &[(0, TARGET_AREA), (1, STEP_AREA)]));
        let mut agent = FeagiAgent::new(network(brain.zenoh), test_uuid("limits"), id("limits"), &units(), SafeStop::LeftToController).unwrap();
        allowed_burst(&mut agent);
        Self { brain, agent }
    }

    fn position(&mut self) -> Option<f32> {
        self.agent.read_servo(SERVO_UNIT, 0)
    }

    fn stop(self) {
        self.agent.disconnect();
        self.brain.stop();
    }
}

fn send(agent: &mut FeagiAgent, unit: usize, channel: u16, value: f32) {
    // The agent sends all channels of a sensor together, so the other step direction is set to nothing
    if unit == STEPS {
        agent.set_sensor(unit, 0, 1 - channel, &[0.0]).unwrap();
    }
    agent.set_sensor(unit, 0, channel, &[value]).unwrap();
    agent.send();
}

/// Sends a value before each of these bursts and reads the servo after each
fn drive(agent: &mut FeagiAgent, unit: usize, channel: u16, bursts: u32) -> Vec<Option<f32>> {
    (0..bursts)
        .map(|_| {
            send(agent, unit, channel, 1.0);
            next_burst(agent);
            agent.read_servo(SERVO_UNIT, 0)
        })
        .collect()
}

#[test]
fn steps_wait_for_a_position_and_end_at_both_ends_of_the_range() {
    let mut body = Body::new();
    assert!(
        drive(&mut body.agent, STEPS, FORWARD, 10).iter().all(Option::is_none),
        "no position was reported"
    );

    for (start, towards, away, end) in [(0.995, FORWARD, BACKWARD, 1.0), (0.005, BACKWARD, FORWARD, 0.0)] {
        body.agent.set_start_position(SERVO_UNIT, 0, start).unwrap();
        let values = drive(&mut body.agent, STEPS, towards, 20);
        assert!(
            values.iter().all(|value| value.is_some_and(|value| (0.0..=1.0).contains(&value))),
            "{values:?}"
        );
        assert_eq!(values.last(), Some(&Some(end)));
        // Nothing was saved up past the end: the way back starts at once
        let back = drive(&mut body.agent, STEPS, away, 5).last().copied().flatten().unwrap();
        assert!(back != end && (back - end).abs() < 0.02, "{back} from {end}");
    }
    body.stop();
}

#[test]
fn a_stuck_joint_is_held_until_its_position_is_reported_again() {
    let mut body = Body::new();
    body.agent.set_start_position(SERVO_UNIT, 0, 0.5).unwrap();
    assert!(drive(&mut body.agent, TARGET, 0, 3).last().copied().flatten().is_some());

    // The joint says that it stays where it was
    let start = Instant::now();
    let mut has_moved = false;
    loop {
        send(&mut body.agent, TARGET, 0, 1.0);
        next_burst(&mut body.agent);
        // Only a read moves the value on, away from where the joint says it is. Held, it is where the joint is again
        let given = body.position();
        if has_moved && given == Some(0.5) {
            break;
        }
        has_moved |= given != Some(0.5);
        body.agent.report_position(SERVO_UNIT, 0, 0.5).unwrap();
        assert!(start.elapsed() < LIMIT, "never held");
    }
    // The servo is given where the joint is, and a target does not end the hold
    assert_eq!(drive(&mut body.agent, TARGET, 0, 3).last(), Some(&Some(0.5)));

    std::thread::sleep(Duration::from_millis(300));
    body.agent.report_position(SERVO_UNIT, 0, 0.2).unwrap();
    let position = body.position().unwrap();
    assert!((position - 0.2).abs() < 0.02, "{position}");
    body.stop();
}

#[test]
fn nothing_old_comes_back_after_a_lost_link() {
    let zenoh = free_address();
    let brain = start_brain_of_the_body(zenoh);
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("limits"), id("limits"), &units(), SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    agent.set_start_position(SERVO_UNIT, 0, 0.5).unwrap();
    assert!(drive(&mut agent, TARGET, 0, 3).last().copied().flatten().is_some());

    stop_brain(brain);
    let start = Instant::now();
    while !matches!(agent.next_event(LIMIT), AgentEvent::Lost(_)) {
        assert!(start.elapsed() < LIMIT);
    }
    assert_eq!(agent.read_servo(SERVO_UNIT, 0), None);

    let brain = start_brain_of_the_body(zenoh);
    let start = Instant::now();
    while !matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }) {
        assert!(start.elapsed() < LIMIT, "the agent does not come back");
    }
    allowed_burst(&mut agent);
    assert!(drive(&mut agent, TARGET, 0, 5).iter().all(Option::is_none));
    agent.report_position(SERVO_UNIT, 0, 0.8).unwrap();
    let value = drive(&mut agent, STEPS, FORWARD, 3).last().copied().flatten().unwrap();
    assert!((value - 0.8).abs() < 0.05, "{value}");
    agent.disconnect();
    stop_brain(brain);
}

#[test]
fn a_pointer_moves_from_its_reported_position_only_once_a_brain_commands_it() {
    const POINTER: usize = 1;
    let units = [
        proximity().with_channels(NonZeroU16::new(3).unwrap()),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::SpatialPointer))
            .with_channel_size(0, [3, 1, DEPTH])
            .expect("a pointer has an area 0"),
    ];
    let brain = Brain::start_with_genome(connected_genome(BURSTS_PER_SECOND, &units, &[(0, 1)]));
    let mut agent = FeagiAgent::new(network(brain.zenoh), test_uuid("pointer"), id("pointer"), &units, SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    // After the connect, which clears every position
    for axis in 0..3 {
        agent.report_pointer_position(POINTER, 0, axis, 0.5).unwrap();
    }
    for _ in 0..5 {
        next_burst(&mut agent);
        assert_eq!([0, 1, 2].map(|axis| agent.read_pointer(POINTER, 0, axis)), [None; 3], "no command yet");
    }
    assert_eq!(agent.motor_values(POINTER, 0), None, "a place is only given by the gate");

    let places: [f32; 3] = [1.0, 0.25, 1.0];
    let start = Instant::now();
    let mut before = [0.5; 3];
    while before.iter().zip(places).any(|(before, place)| (before - place).abs() > 0.06) {
        for (channel, value) in places.into_iter().enumerate() {
            agent.set_sensor(0, 0, channel as u16, &[value]).unwrap();
        }
        agent.send();
        next_burst(&mut agent);
        for (axis, before) in before.iter_mut().enumerate() {
            let Some(now) = agent.read_pointer(POINTER, 0, axis as u8) else { continue };
            assert!((now - *before).abs() <= 0.1001, "{before} to {now}");
            *before = now;
        }
        assert!(start.elapsed() < LIMIT, "still at {before:?}");
    }
    // Half of the range at a third of it a second
    assert!(start.elapsed() > Duration::from_millis(1100), "{:?}", start.elapsed());
    agent.disconnect();
    brain.stop();
}

#[test]
fn a_far_target_is_reached_step_by_step() {
    let mut body = Body::new();
    assert!(drive(&mut body.agent, TARGET, 0, 5).iter().all(Option::is_none), "no position is known");
    body.agent.set_start_position(SERVO_UNIT, 0, 0.1).unwrap();
    let start = Instant::now();
    let mut before = 0.1;
    while before < 0.9 {
        let now = drive(&mut body.agent, TARGET, 0, 1)[0].unwrap();
        assert!(now >= before && now - before <= 0.1001, "{before} to {now}");
        before = now;
        assert!(start.elapsed() < LIMIT, "still at {before}");
    }
    // 0.8 of the range at a third of it a second
    assert!(start.elapsed() > Duration::from_millis(1800), "{:?}", start.elapsed());
    body.stop();
}
