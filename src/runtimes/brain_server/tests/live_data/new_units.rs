//! Sound, pictures, poses, text and on/off through the agent library, against a brain

use super::area_locks::Brain;
use super::genome::connected_genome;
use super::*;
use crate::io_units::MotorUnit;
use crate::pns::agent::{Joint, SpectrumColumn};

#[test]
fn each_new_unit_is_sent_and_read_once() {
    const PICTURE: [u32; 3] = [4, 2, 3];
    const SOUND: [u32; 3] = [2, 4, 1];
    const JOINTS: [u32; 3] = [4, 1, 2];
    const ONE: [u32; 3] = [1, 1, 1];
    const TOKEN: [u32; 3] = [1, 1, 4];
    let sensor = |unit| Unit::Sensor(unit);
    let motor = |unit| Unit::Motor(unit);
    let units = [
        (sensor(SensorUnit::SimpleVision), PICTURE),
        (sensor(SensorUnit::AudioInput), SOUND),
        (sensor(SensorUnit::MiscInput), JOINTS),
        (sensor(SensorUnit::DigitalGpio), ONE),
        (sensor(SensorUnit::TextInput), TOKEN),
        (motor(MotorUnit::SimpleVisionOutput), PICTURE),
        (motor(MotorUnit::AudioOutput), SOUND),
        (motor(MotorUnit::PoseEstimation), JOINTS),
        (motor(MotorUnit::DigitalGpioOutput), ONE),
        (motor(MotorUnit::MiscOutput), TOKEN),
    ]
    .map(|(unit, size)| CorticalUnitSpawnRequest::new(unit).with_channel_size(0, size).expect("an area"));
    let connections = [(0, 5), (1, 6), (2, 7), (3, 8), (4, 9)];
    // As a brain that was saved to a file and loaded again
    let saved = connected_genome(BURSTS_PER_SECOND, &units, &connections).to_file_bytes().expect("saved");
    let brain = Brain::start_with_genome(GenomeStorageLiteOrFull::from_file_bytes(&saved).expect("loaded"));
    let mut agent = FeagiAgent::new(network(brain.zenoh), test_uuid("new units"), id("new units"), &units, SafeStop::LeftToController).unwrap();
    let nothing = |agent: &mut FeagiAgent| {
        for _ in 0..5 {
            next_burst(agent);
            assert!(agent.read_pose(7, 0).is_none() && agent.read_on(8, 0).is_none());
        }
    };
    assert!(matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }));
    nothing(&mut agent);

    let mut picture = [0; 4 * 2 * 3];
    picture[0] = 255;
    let sound = [SpectrumColumn::default(), SpectrumColumn { magnitude: 1.0, phase_step: 3 }];
    // Joint 1 at the far end of the width
    let mut joints = [0.0; 4 * 2];
    joints[7] = 1.0;
    // The brain commands both, but may not move the body
    agent.set_sensor(2, 0, 0, &joints).unwrap();
    agent.set_sensor_on(3, 0, 0, true).unwrap();
    agent.send_confirmed(LIMIT).unwrap();
    nothing(&mut agent);
    agent.set_sensor(2, 0, 0, &[0.0; 4 * 2]).unwrap();
    agent.set_sensor_on(3, 0, 0, false).unwrap();
    agent.send_confirmed(LIMIT).unwrap();
    nothing(&mut agent);

    // Allowed, but no command since
    allowed_burst(&mut agent);
    nothing(&mut agent);

    let mut seen = [false; 5];
    let mut is_on = true;
    let start = Instant::now();
    while seen != [true; 5] || agent.read_on(8, 0) != Some(false) {
        assert!(start.elapsed() < LIMIT, "{seen:?}");
        agent.set_sensor_picture(0, 0, 0, &picture).unwrap();
        agent.set_sensor_spectrum(1, 0, 0, &sound).unwrap();
        agent.set_sensor(2, 0, 0, &joints).unwrap();
        agent.set_sensor_on(3, 0, 0, is_on).unwrap();
        agent.set_sensor_token(4, 0, 0, 4).unwrap();
        agent.send();
        next_burst(&mut agent);
        seen[0] |= agent.motor_picture(5, 0).is_some_and(|bytes| bytes[0] > 0);
        seen[1] |= agent.motor_spectrum(6, 0) == Some(&sound[..]);
        let far = |joint: Joint| joint.x == 1.0 && joint.confidence > 0.0;
        seen[2] |= agent.read_pose(7, 0).is_some_and(|pose| pose[1].is_some_and(far));
        seen[3] |= agent.read_on(8, 0) == Some(true);
        // The token 4 is the value 5, the second and fourth bit
        seen[4] |= agent.motor_values(9, 0).is_some_and(|values| values.iter().map(|value| *value > 0.0).eq([false, true, false, true]));
        is_on &= !seen[3];
    }
    agent.disconnect();
    brain.stop();
}
