//! What an agent gives of its motors once its link to the brain is gone

use super::genome::{connected_genome, servo};
use super::*;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;
use crate::feagi_agent_loop::agent::FeagiAgent;

/// The units of the body, by their places in the list the agent is made with
const GRID: usize = 2;
const PERCENTAGE: usize = 3;
const SERVO_UNIT: usize = 4;
/// Along the depth of the grid
const CELLS: u32 = 4;

fn units() -> [CorticalUnitSpawnRequest; 6] {
    let deep = |unit, voxels| CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [1, 1, voxels]).unwrap();
    [
        deep(Unit::Sensor(SensorUnit::MiscInput), CELLS),
        proximity(),
        deep(Unit::Motor(MotorUnit::MiscOutput), CELLS),
        deep(Unit::Motor(MotorUnit::CountOutput), DEPTH),
        servo(),
        // A sensor of its own for the servo, as what a neuron gives is shared among its connections. A servo has three
        // areas, so this one is at place 7
        proximity().with_group(1),
    ]
}

/// The grid, the percentage motor and the servo
fn motors(agent: &mut FeagiAgent) -> (Vec<f32>, Vec<f32>, Option<f32>) {
    (
        agent.motor_values(GRID, 0).unwrap().to_vec(),
        agent.motor_values(PERCENTAGE, 0).unwrap().to_vec(),
        agent.read_servo(SERVO_UNIT, 0),
    )
}

#[test]
fn no_motor_value_from_before_a_reconnect_is_given() {
    let zenoh = free_address();
    let genome = || connected_genome(BURSTS_PER_SECOND, &units(), &[(0, 2), (1, 3), (7, 4)]);
    let brain = start_brain_with_genome(zenoh, free_address(), genome());
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("old values"), id("old values"), &units(), SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    let at_the_start = motors(&mut agent);
    agent.set_start_position(SERVO_UNIT, 0, 0.5).unwrap();

    let start = Instant::now();
    loop {
        agent.set_sensor(0, 0, 0, &[1.0; CELLS as usize]).unwrap();
        agent.set_sensor(1, 0, 0, &[0.7]).unwrap();
        agent.set_sensor(5, 0, 0, &[0.7]).unwrap();
        agent.send();
        next_burst(&mut agent);
        let now = motors(&mut agent);
        if now.0 != at_the_start.0 && now.1 != at_the_start.1 && now.2 != at_the_start.2 {
            break;
        }
        assert!(start.elapsed() < LIMIT, "{now:?}");
    }

    stop_brain(brain);
    let start = Instant::now();
    while !matches!(agent.next_event(LIMIT), AgentEvent::Lost(_)) {
        assert!(start.elapsed() < LIMIT);
    }

    let brain = start_brain_with_genome(zenoh, free_address(), genome());
    let start = Instant::now();
    while !matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }) {
        assert!(start.elapsed() < LIMIT, "the agent does not come back");
    }
    assert_eq!(agent.motor_values(GRID, 0), None, "not allowed to move by the new connection");
    allowed_burst(&mut agent);
    assert_eq!(motors(&mut agent), at_the_start, "right after the reconnect");
    // Nothing was sent to the new brain, so nothing fires
    for _ in 0..5 {
        next_burst(&mut agent);
        assert_eq!(motors(&mut agent), at_the_start);
    }
    agent.disconnect();
    stop_brain(brain);
}
