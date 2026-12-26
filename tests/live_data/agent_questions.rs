//! Programs ask over REST which agents are registered, and whether they send anything

use super::area_locks::Brain;
use super::*;
use serde_json::{json, Value};

fn ask(brain: &Brain, path: &str) -> Value {
    let (status, body) = brain.call("GET", path, "");
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// Asks until the answer is the expected one, as frames and leaving take a moment to arrive
fn wait_for(brain: &Brain, path: &str, expected: Value) {
    let start = Instant::now();
    loop {
        let answer = ask(brain, path);
        if answer == expected {
            return;
        }
        assert!(start.elapsed() < LIMIT, "{path}: {answer} and not {expected}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const LIST: &str = "/v1/agent/list";
const INPUT: &str = "/v1/input/sensor_snapshot/last";

fn stats(name: &str, frames: u64) -> Value {
    json!({ "source_id": name, "frames_received": frames, "sequential_frames_received": 0 })
}

/// How long to wait for what a sensor frame does before it is taken as lost
const LOST_AFTER: Duration = Duration::from_millis(500);

/// Sends the frame, and the same one again for as long as it has not had its effect. A sensor frame may be lost on the way
fn send_until(sends: &Connection, frame: &[u8], mut has_arrived: impl FnMut() -> bool) {
    let start = Instant::now();
    loop {
        sends.send_sensor_frame(frame);
        let sent = Instant::now();
        while sent.elapsed() < LOST_AFTER {
            if has_arrived() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(start.elapsed() < LIMIT, "the frame had no effect");
    }
}

/// Sends a right frame until that many are counted. A repeat counts once, as only newer sequence numbers do
fn send_until_counted(brain: &Brain, sends: &Connection, sequence: u32, counted: u64) {
    let expected = json!({ "frame_stats": [stats("sends", counted)] });
    send_until(sends, &sensor_frame(sends, sequence, 0, 0), || ask(brain, INPUT) == expected);
}

#[test]
fn a_source_without_a_name_is_an_empty_text_over_rest() {
    let brain = Brain::start_with_genome(sensor_to_motor_genome(BURSTS_PER_SECOND));
    let units = heapless::Vec::from_slice(&[proximity()]).unwrap();
    let sends = Connection::open(network(brain.zenoh), None, &units, &heapless::Vec::new()).unwrap();
    let expected = json!({ "frame_stats": [stats("", 1)] });
    send_until(&sends, &sensor_frame(&sends, 1, 0, 0), || ask(&brain, INPUT) == expected);
    drop(sends);
    brain.stop();
}

#[test]
fn programs_see_which_agents_are_there_and_what_they_sent() {
    let brain = Brain::start_with_genome(sensor_to_motor_genome(BURSTS_PER_SECOND));
    assert_eq!(ask(&brain, LIST), json!([]));
    assert_eq!(ask(&brain, INPUT), json!({ "frame_stats": [] }));

    let sends = connection(brain.zenoh, "sends", &[proximity()]).unwrap();
    let listens = connection(brain.zenoh, "listens", &[count_motor()]).unwrap();
    // There as soon as they are registered, but only what sends is a source of input
    assert_eq!(ask(&brain, LIST), json!(["sends", "listens"]));
    assert_eq!(ask(&brain, INPUT), json!({ "frame_stats": [] }));

    for sequence in 1..=3 {
        send_until_counted(&brain, &sends, sequence, u64::from(sequence));
    }

    // A frame that is refused is none that was received. The next right one is counted after it
    // The brain says that it refused it, so it did arrive before the count is looked at
    let refusal = Some(Some((4, FrameError::VoxelOutside)));
    send_until(&sends, &sensor_frame(&sends, 4, 0, DEPTH), || {
        sends.read_next(|header, _| header.refused).expect("connected") == refusal
    });
    send_until_counted(&brain, &sends, 5, 4);

    listens.close();
    wait_for(&brain, LIST, json!(["sends"]));

    // Under the same name again, it takes the place of the first and starts from 0
    let again = connection(brain.zenoh, "sends", &[proximity()]).unwrap();
    assert_eq!(ask(&brain, LIST), json!(["sends"]));
    assert_eq!(ask(&brain, INPUT), json!({ "frame_stats": [] }));

    sends.close();
    again.close();
    wait_for(&brain, LIST, json!([]));
    brain.stop();
}

#[test]
fn programs_read_what_an_agent_registered_also_after_it_left() {
    let brain = Brain::start_with_genome(sensor_to_motor_genome(BURSTS_PER_SECOND));
    let sends = connection(brain.zenoh, "sends", &[proximity()]).unwrap();

    let all = ask(&brain, "/v1/agent/capabilities/all");
    assert_eq!(
        all,
        json!({ "sends": { "agent_name": "sends", "capabilities": { "send_sensor_data": true, "sensory": true } } })
    );
    assert_eq!(ask(&brain, "/v1/agent/capabilities/all?capability=motor"), json!({}));
    assert_eq!(ask(&brain, "/v1/agent/capabilities/all?capability=motor,sensory&agent_type=unknown"), all);
    assert_eq!(ask(&brain, "/v1/agent/capabilities/all?capability=camera"), json!({}));
    assert_eq!(ask(&brain, "/v1/agent/capabilities/all?agent_type=camera"), json!({}));
    let with_units = ask(&brain, "/v1/agent/capabilities/all?include_device_registrations=true");
    let registered = &with_units["sends"]["device_registrations"];
    assert!(registered["input_units_and_encoder_properties"]["Proximity"].is_array(), "{with_units}");

    sends.close();
    wait_for(&brain, LIST, json!([]));
    let stored = ask(&brain, "/v1/agent/sends/device_registrations");
    assert_eq!(stored, json!({ "device_registrations": registered, "agent_id": "sends" }));
    let unknown = ask(&brain, "/v1/agent/nobody/device_registrations");
    assert_eq!(unknown["device_registrations"]["input_units_and_encoder_properties"], json!({}));
}

#[test]
fn programs_register_over_rest_in_the_old_form() {
    let brain = Brain::start_with_genome(sensor_to_motor_genome(BURSTS_PER_SECOND));
    let sends = connection(brain.zenoh, "sends", &[proximity()]).unwrap();
    let registered = ask(&brain, "/v1/agent/sends/device_registrations")["device_registrations"].clone();
    let body = json!({ "device_registrations": registered }).to_string();
    let (status, reply) = brain.call("POST", "/v1/agent/by_hand/device_registrations", &body);
    assert_eq!(status, 200, "{reply}");
    wait_for(
        &brain,
        "/v1/agent/by_hand/device_registrations",
        json!({ "device_registrations": registered, "agent_id": "by_hand" }),
    );
    // Claimed nothing and connected nobody
    assert_eq!(ask(&brain, LIST), json!(["sends"]));

    let capabilities = json!({ "device_registrations": registered, "motor": { "rate_hz": 100_000.0 } });
    let body = json!({ "agent_id": "too_fast", "capabilities": capabilities }).to_string();
    let (status, reply) = brain.call("POST", "/v1/agent/register", &body);
    assert_eq!(status, 400, "{reply}");

    let mut wider = registered.clone();
    wider["input_units_and_encoder_properties"]["Proximity"][0][0]["device_grouping"]
        .as_array_mut()
        .unwrap()
        .push(registered["input_units_and_encoder_properties"]["Proximity"][0][0]["device_grouping"][0].clone());
    let body = json!({ "device_registrations": wider }).to_string();
    let (status, reply) = brain.call("POST", "/v1/agent/wider/device_registrations", &body);
    assert_eq!(status, 409, "{reply}");
    sends.close();
    brain.stop();
}
