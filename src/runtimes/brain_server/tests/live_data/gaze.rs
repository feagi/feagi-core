//! Gaze: the brain's voxels reach the agent as typed gaze commands, only while it may move the body

use super::genome::connected_genome;
use super::manual_stimulation::call;
use super::*;
use crate::io_units::{CorticalUnitSpawnRequest, GazeCommands, MotorUnit, SensorUnit, Unit};

/// After the sensors that drive its centre and its size
const GAZE: usize = 2;
const SIZE_AREA: [u32; 3] = [2, 1, 10];
/// More than a value takes through the brain to the agent
const BURSTS_THROUGH: u32 = 8;

/// Two sensors whose voxels drive the same voxels of the two areas of a gaze of two channels
fn units(centre: [u32; 3]) -> [CorticalUnitSpawnRequest; 3] {
    let sensor = |group, size| {
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput))
            .with_group(group)
            .with_channel_size(0, size)
            .expect("a sensor area")
    };
    let [width, height, depth] = centre;
    [
        sensor(0, centre),
        sensor(1, SIZE_AREA),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
            .with_channels(2.try_into().unwrap())
            .with_channel_size(0, [width / 2, height, depth])
            .expect("a gaze centre"),
    ]
}

/// Sets both sensors: `centre_voxels` fire in the first, and the first voxel of the second if anything does
fn set(agent: &mut FeagiAgent, centre: [u32; 3], centre_voxels: &[usize]) {
    let mut values = vec![0.0; centre.iter().product::<u32>() as usize];
    centre_voxels.iter().for_each(|voxel| values[*voxel] = 1.0);
    let mut size = vec![0.0; SIZE_AREA.iter().product::<u32>() as usize];
    size[0] = if centre_voxels.is_empty() { 0.0 } else { 1.0 };
    agent.set_sensor(0, 0, 0, &values).unwrap();
    agent.set_sensor(1, 0, 0, &size).unwrap();
    agent.send().expect("connected");
}

fn pass(agent: &mut FeagiAgent) {
    for _ in 0..BURSTS_THROUGH {
        next_burst(agent);
    }
}

fn numbers(commands: GazeCommands) -> [Option<f32>; 3] {
    [commands.x, commands.y, commands.size]
}

fn assert_quiet(agent: &mut FeagiAgent) {
    for _ in 0..BURSTS_THROUGH {
        for channel in 0..2 {
            let commands = agent.take_gaze(GAZE, channel).expect("may move");
            assert_eq!(numbers(commands), [None; 3]);
        }
        next_burst(agent);
    }
}

/// Fires the voxels and waits for the command of both channels
fn command(agent: &mut FeagiAgent, centre: [u32; 3], voxels: &[usize], expected: [f32; 2]) {
    set(agent, centre, voxels);
    let start = Instant::now();
    loop {
        next_burst(agent);
        let first = numbers(agent.take_gaze(GAZE, 0).expect("may move"));
        if first.iter().all(Option::is_some) {
            let second = agent.take_gaze(GAZE, 1).expect("may move");
            let [x, y] = expected.map(Some);
            assert_eq!(first, [x, y, Some(1.0)]);
            assert_eq!(numbers(second), [x, y, None]);
            return;
        }
        assert!(start.elapsed() < LIMIT, "no command");
    }
}

fn run(centre: [u32; 3], voxels: &[usize], expected: [f32; 2], has_stop_timer: bool) {
    let (address, rest) = (free_address(), free_address());
    let units = units(centre);
    let genome = connected_genome(BURSTS_PER_SECOND, &units, &[(0, 2), (1, 3)]);
    let brain = start_brain_with_genome(address, rest, genome);
    let mut agent = FeagiAgent::new(network(address), test_uuid("gaze"), id("gaze"), &units, SafeStop::LeftToController).unwrap();
    if has_stop_timer {
        agent.stop_without_brain(Duration::from_millis(450)).expect("a stop time");
    }
    next_burst(&mut agent);

    // Without the permission the brain's commands give nothing
    set(&mut agent, centre, voxels);
    pass(&mut agent);
    assert_eq!(agent.take_gaze(GAZE, 0), None);
    set(&mut agent, centre, &[]);
    pass(&mut agent);
    allowed_burst(&mut agent);
    assert_quiet(&mut agent);
    command(&mut agent, centre, voxels, expected);

    // A pause with commands not yet taken
    pass(&mut agent);
    set(&mut agent, centre, &[]);
    pass(&mut agent);
    assert_eq!(call(rest, "/v1/burst_engine/hold", &serde_json::Value::Null).0, 200);
    while !matches!(agent.next_event(LIMIT), AgentEvent::Paused) {}
    assert_eq!(agent.take_gaze(GAZE, 0), None);
    assert_eq!(call(rest, "/v1/burst_engine/resume", &serde_json::Value::Null).0, 200);
    next_burst(&mut agent);
    // A pause ends the permission only with a stop timer
    if has_stop_timer {
        assert_eq!(agent.take_gaze(GAZE, 0), None, "not allowed again yet");
        allowed_burst(&mut agent);
    }
    assert_quiet(&mut agent);
    command(&mut agent, centre, voxels, expected);

    agent.disconnect();
    stop_brain(brain);
}

#[test]
fn a_plane_centre_and_a_size_arrive_only_while_the_brain_may_move_the_body() {
    // The last voxel: all the way across and down
    run([16, 8, 1], &[16 * 8 - 1], [1.0, 1.0], true);
}

#[test]
fn a_centre_of_two_deep_columns_arrives_only_while_the_brain_may_move_the_body() {
    // For each channel the highest value across and the lowest down
    run([4, 1, 10], &[0, 19, 20, 39], [1.0, 0.0], false);
}
