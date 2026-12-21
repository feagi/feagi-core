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

#[test]
fn programs_see_which_agents_are_there_and_what_they_sent() {
    let brain = Brain::start_with_genome(sensor_to_motor_genome(BURSTS_PER_SECOND));
    assert_eq!(ask(&brain, LIST), json!({ "agent_ids": [] }));
    assert_eq!(ask(&brain, INPUT), json!({ "frame_stats": [] }));

    let sends = connection(brain.zenoh, "sends", &[proximity()]).unwrap();
    let listens = connection(brain.zenoh, "listens", &[servo()]).unwrap();
    // There as soon as they are registered, but only what sends is a source of input
    assert_eq!(ask(&brain, LIST), json!({ "agent_ids": ["sends", "listens"] }));
    assert_eq!(ask(&brain, INPUT), json!({ "frame_stats": [] }));

    for sequence in 1..=3 {
        sends.send_sensor_frame(&sensor_frame(&sends, sequence, 0, 0));
    }
    wait_for(&brain, INPUT, json!({ "frame_stats": [stats("sends", 3)] }));

    // A frame that is refused is none that was received. The next right one is counted after it
    sends.send_sensor_frame(&sensor_frame(&sends, 4, 0, DEPTH));
    sends.send_sensor_frame(&sensor_frame(&sends, 5, 0, 0));
    wait_for(&brain, INPUT, json!({ "frame_stats": [stats("sends", 4)] }));

    listens.close();
    wait_for(&brain, LIST, json!({ "agent_ids": ["sends"] }));

    // Under the same name again, it takes the place of the first and starts from 0
    let again = connection(brain.zenoh, "sends", &[proximity()]).unwrap();
    assert_eq!(ask(&brain, LIST), json!({ "agent_ids": ["sends"] }));
    assert_eq!(ask(&brain, INPUT), json!({ "frame_stats": [] }));

    sends.close();
    again.close();
    wait_for(&brain, LIST, json!({ "agent_ids": [] }));
    brain.stop();
}
