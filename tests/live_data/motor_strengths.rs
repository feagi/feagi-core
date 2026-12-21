//! Motors whose values are in the charge their neurons fire with: grids, pictures and segmented pictures

use super::area_kinds::{fired_after, frame_of};
use super::area_locks::Brain;
use super::genome::connected_genome;
use super::*;
use feagi_genome::basis::cortical_unit::MotorUnit;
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
