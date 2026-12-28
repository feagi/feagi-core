//! Motors whose values are in the charge their neurons fire with: grids, pictures and segmented pictures

use super::area_kinds::{fired_after, frame_of};
use super::area_locks::Brain;
use super::genome::connected_genome;
use super::*;
use core::num::NonZeroU16;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;
use crate::feagi_agent_loop::agent::ValueShape;
use serde_json::json;

const NUMBER_CLASSES: u32 = 19;
/// Below the strength of the first class
const THRESHOLD_FOR_CLASSES: f64 = 0.01;

/// Values that take all the bits of a strength, and reach the threshold of a new motor
const VALUES: [f32; 4] = [1.0, 1.1, 2.7182817, 200.3];

fn line(unit: Unit, voxels: u32) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [voxels, 1, 1]).unwrap()
}

fn voxels(values: &[f32]) -> Vec<(u32, f32)> {
    (0..).zip(values.iter().copied()).collect()
}

/// What fired, in the order of the areas and of their voxels
fn sorted(mut fired: Vec<(usize, Vec<(u32, f32)>)>) -> Vec<(usize, Vec<(u32, f32)>)> {
    fired.sort_by_key(|(area, _)| *area);
    for (_, voxels) in &mut fired {
        voxels.sort_by_key(|(place, _)| *place);
    }
    fired
}

/// The servo is between motors with strengths, and still only says which voxel fired
#[test]
fn a_motor_gives_the_charge_its_neurons_fired_with() {
    const GRID_IN: usize = 0;
    const DEPTH_IN: usize = 1;
    const GRID_OUT: usize = 2;
    const SERVO_OUT: usize = 3;
    const PICTURE_OUT: usize = 6;
    let number = VALUES.len() as u32;
    // Along the depth, as the values of a servo are
    let deep = |unit| CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [1, 1, number]).unwrap();
    let units = [
        deep(Unit::Sensor(SensorUnit::MiscInput)),
        line(Unit::Sensor(SensorUnit::DepthMap), number),
        deep(Unit::Motor(MotorUnit::MiscOutput)),
        deep(Unit::Motor(MotorUnit::PositionalServo)),
        line(Unit::Motor(MotorUnit::SimpleVisionOutput), number),
    ];
    let connections = [(GRID_IN, GRID_OUT), (GRID_IN, SERVO_OUT), (DEPTH_IN, PICTURE_OUT)];
    let brain = Brain::start_with_genome(connected_genome(BURSTS_PER_SECOND, &units, &connections));
    let body = connection(brain.zenoh, "body", &units).unwrap();

    // The grid has two connections, and a neuron shares what it gives among them
    let shared = VALUES.map(|value| value * 2.0);
    let pictured = VALUES.map(|value| value * 1.5);
    body.send_sensor_frame(&frame_of(&body, 1, &[(GRID_IN, voxels(&shared)), (DEPTH_IN, voxels(&pictured))]));
    let expected = vec![
        (GRID_OUT, voxels(&VALUES)),
        (SERVO_OUT, voxels(&VALUES.map(|_| 1.0))),
        (PICTURE_OUT, voxels(&pictured)),
    ];
    assert_eq!(sorted(fired_after(&body, 1)), expected);
    body.close();
    brain.stop();
}

/// Every pixel is another class. A new motor has a threshold of 1, which only the last class reaches, so it gets a lower one
#[test]
fn every_class_of_a_segmented_picture_comes_back() {
    let units = [
        line(Unit::Sensor(SensorUnit::ObjectSegmentationInput), NUMBER_CLASSES),
        line(Unit::Motor(MotorUnit::ObjectSegmentationOutput), NUMBER_CLASSES),
    ];
    let brain = Brain::start_with_genome(connected_genome(BURSTS_PER_SECOND, &units, &[(0, 1)]));
    let edit = json!({ "cortical_id": brain.motor(), "neuron_fire_threshold": THRESHOLD_FOR_CLASSES });
    let (status, body) = brain.call("PUT", "/v1/cortical_area/cortical_area", &edit.to_string());
    assert_eq!(status, 200, "{body}");
    let agent = connection(brain.zenoh, "segments", &units).unwrap();

    let strengths: Vec<_> = (0..NUMBER_CLASSES).map(|class| (class + 1) as f32 / NUMBER_CLASSES as f32).collect();
    agent.send_sensor_frame(&frame_of(&agent, 1, &[(0, voxels(&strengths))]));
    let fired = sorted(fired_after(&agent, 1));
    assert_eq!(fired, [(1, voxels(&strengths))]);
    let classes = fired[0]
        .1
        .iter()
        .map(|(_, strength)| (strength * NUMBER_CLASSES as f32).round() as u32 - 1);
    assert!(classes.eq(0..NUMBER_CLASSES));
    agent.close();
    brain.stop();
}

/// Every voxel of a colour picture has another strength
#[test]
fn a_whole_picture_comes_back() {
    const FIRES: f32 = 200.0;
    let units = [Unit::Sensor(SensorUnit::SimpleVision), Unit::Motor(MotorUnit::SimpleVisionOutput)]
        .map(|unit| CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [128, 128, 3]).unwrap());
    let brain = Brain::start_with_genome(connected_genome(BURSTS_PER_SECOND, &units, &[(0, 1)]));
    let agent = connection(brain.zenoh, "picture", &units).unwrap();
    let picture: Vec<_> = (0..128 * 128 * 3).map(|place| (place, FIRES + place as f32)).collect();
    agent.send_sensor_frame(&frame_of(&agent, 1, &[(0, picture.clone())]));
    // Not `assert_eq`, which would print all of it
    assert!(sorted(fired_after(&agent, 1)) == [(1, picture)]);
    agent.close();
    brain.stop();
}

/// Two channels of 4 x 3 x 2, through the agent library. The channel that falls silent keeps its values
#[test]
fn an_agent_writes_and_reads_grids() {
    const VALUES_PER_CHANNEL: usize = 4 * 3 * 2;
    const BURSTS: u32 = 100;
    let units = [Unit::Sensor(SensorUnit::MiscInput), Unit::Motor(MotorUnit::MiscOutput)].map(|unit| {
        let request = CorticalUnitSpawnRequest::new(unit).with_channels(NonZeroU16::new(2).unwrap());
        request.with_channel_size(0, [4, 3, 2]).unwrap()
    });
    let brain = Brain::start_with_genome(connected_genome(BURSTS_PER_SECOND, &units, &[(0, 1)]));
    for area in [brain.sensor(), brain.motor()] {
        let edit = json!({ "cortical_id": area, "neuron_fire_threshold": 0.1 });
        let (status, body) = brain.call("PUT", "/v1/cortical_area/cortical_area", &edit.to_string());
        assert_eq!(status, 200, "{body}");
    }
    let mut agent = FeagiAgent::new(network(brain.zenoh), test_uuid("grids"), id("grids"), &units, SafeStop::LeftToController).unwrap();
    let shape = Some(ValueShape::Grid {
        channels: 2,
        size: [4, 3, 2],
    });
    assert_eq!((agent.sensor_shape(0, 0), agent.motor_shape(1, 0)), (shape, shape));
    assert!(matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }));
    allowed_burst(&mut agent);

    let mut expected = vec![0.0; 2 * VALUES_PER_CHANNEL];
    for (place, value) in [(0, 0.2), (1, 0.4), (2, 0.6), (7, 0.8), (23, 1.0), (VALUES_PER_CHANNEL + 5, 0.5)] {
        expected[place] = value;
    }
    let (first, second) = expected.split_at(VALUES_PER_CHANNEL);
    agent.set_sensor(0, 0, 0, first).unwrap();
    agent.set_sensor(0, 0, 1, second).unwrap();
    let wait_for = |agent: &mut FeagiAgent, changed: [bool; 2]| {
        agent.send_confirmed(LIMIT).unwrap();
        let arrived = (0..BURSTS).any(|_| {
            next_burst(agent);
            agent.changed_channels(1).unwrap() == changed
        });
        assert!(arrived, "{:?}", agent.changed_channels(1));
    };
    wait_for(&mut agent, [true, true]);
    assert_eq!(agent.motor_values(1, 0).unwrap(), expected);

    agent.set_sensor(0, 0, 1, &[0.0; VALUES_PER_CHANNEL]).unwrap();
    wait_for(&mut agent, [true, false]);
    assert_eq!(agent.motor_values(1, 0).unwrap(), expected);
    agent.disconnect();
    brain.stop();
}
