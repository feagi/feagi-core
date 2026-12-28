//! What a body does when its motor areas are reset: the server answers, and each kind of motor is read after it

use super::genome::{connected_builder, count_motor, proximity, servo, DEPTH};
use super::*;
use crate::feagi_agent_loop::agent::FeagiAgent;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;

const WHEEL: usize = 1;
const SERVO_UNIT: usize = 3;
const MUSCLE: usize = 5;

fn units() -> [CorticalUnitSpawnRequest; 6] {
    [
        proximity(),
        count_motor(),
        proximity().with_group(1),
        servo(),
        proximity().with_group(2),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Muscle))
            .with_channel_size(0, [1, 1, DEPTH])
            .expect("a muscle has an area 0"),
    ]
}

fn motors(agent: &mut FeagiAgent) -> (f32, f32, f32) {
    (
        agent.motor_values(WHEEL, 0).unwrap()[0],
        agent.read_servo(SERVO_UNIT, 0).unwrap_or(f32::NAN),
        agent.motor_values(MUSCLE, 0).unwrap()[0],
    )
}

#[test]
fn a_wheel_a_servo_and_a_muscle_across_a_reset() {
    let (zenoh, rest) = (free_address(), free_address());
    let (builder, ids) = connected_builder(BURSTS_PER_SECOND, &units(), &[(0, 1), (2, 3), (6, 7)]);
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let brain = start_brain_with_genome(zenoh, rest, genome);
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("reset"), id("reset"), &units(), SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    agent.set_start_position(SERVO_UNIT, 0, 0.5).unwrap();
    for _ in 0..30 {
        for sensor in [0, 2, 4] {
            agent.set_sensor(sensor, 0, 0, &[0.7]).unwrap();
        }
        agent.send();
        next_burst(&mut agent);
        motors(&mut agent);
    }
    let driven = motors(&mut agent);
    assert!(driven.0 > 0.0 && driven.2 > 0.0, "{driven:?}");

    let areas: Vec<String> = [1, 3, 4, 5, 7].map(|place: usize| ids[place].to_base_64().to_string()).to_vec();
    let body = json!({ "area_list": areas }).to_string();
    let mut stream = TcpStream::connect(rest).expect("the server accepts connections");
    write!(
        stream,
        "PUT /v1/cortical_area/reset HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let answer: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1.trim()).unwrap();
    assert_eq!(answer["results"].as_array().map(Vec::len), Some(5), "{answer}");

    for _ in 0..10 {
        next_burst(&mut agent);
        motors(&mut agent);
    }
    let after = motors(&mut agent);
    // A count, as a wheel takes it, and a servo keep their last value
    assert_eq!((after.0, after.1), (driven.0, driven.1));
    assert_eq!(after.2, 0.0, "a muscle goes slack");
    agent.disconnect();
    stop_brain(brain);
}
