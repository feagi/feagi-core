//! A picture goes in as bytes, and the brain fires the voxels of those bytes

use super::genome::connected_genome;
use super::*;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;

const SIZE: [u32; 3] = [4, 2, 3];
const BYTES: usize = 4 * 2 * 3;

#[test]
fn the_brain_fires_the_voxels_of_a_picture() {
    let picture = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision))
        .with_channel_size(0, SIZE)
        .expect("a picture has an area 0");
    let grid = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MiscOutput))
        .with_channel_size(0, SIZE)
        .expect("a grid has an area 0");
    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), connected_genome(BURSTS_PER_SECOND, &[picture, grid], &[(0, 1)]));
    let mut agent = FeagiAgent::new(network(address), test_uuid("camera"), id("camera"), &[picture, grid], SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);

    let mut bytes = [0; BYTES];
    bytes[0] = 255; // Top left, first colour: x 0, y 1, z 0
    bytes[BYTES - 1] = 255; // Bottom right, last colour: x 3, y 0, z 2
    agent.set_sensor_picture(0, 0, 0, &bytes).unwrap();

    // x slowest, then y, then z
    let fired = |agent: &FeagiAgent| -> Vec<usize> {
        let values = agent.motor_values(1, 0).unwrap();
        (0..values.len()).filter(|&place| values[place] > 0.0).collect()
    };
    let start = Instant::now();
    let mut seen = Vec::new();
    while seen.is_empty() {
        assert!(start.elapsed() < LIMIT, "nothing fired");
        agent.send();
        next_burst(&mut agent);
        seen = fired(&agent);
    }
    assert_eq!(seen, [3, 3 * 6 + 2]);

    // Two lit voxels go as bits, a picture that is lit all over as a byte per voxel
    agent.set_sensor_picture(0, 0, 0, &[255; BYTES]).unwrap();
    while seen.len() < BYTES {
        assert!(start.elapsed() < LIMIT, "{seen:?} fired");
        agent.send();
        next_burst(&mut agent);
        seen = fired(&agent);
    }

    drop(agent);
    stop_brain(brain);
}
