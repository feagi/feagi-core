//! An agent that registers gets the areas the genome lacks, all of them or none

use super::*;
use crate::runtimes::brain_server::old_formats::registration::LegacyRegistration;
use crate::runtimes::brain_server::agent_unit::AgentUnit;
use crate::feagi_genome::basis::cortical_unit::{MotorUnit, SensorUnit};
use crate::pns::agent::SpectrumColumn;
use crate::feagi_agent_loop::description::{ChannelDescription, CommandStep, DescriptionRecord, PhysicalRange, UnitDescription};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;

struct Brain {
    zenoh: SocketAddr,
    worker: DesignerBrainServerWorker,
}

impl Brain {
    fn start() -> Self {
        let zenoh = free_address();
        let genome = sensor_to_motor_genome(BURSTS_PER_SECOND);
        let worker = start_brain_that(zenoh, free_address(), genome, true);
        Self { zenoh, worker }
    }
}

fn infrared() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared))
}

#[test]
fn missing_areas_are_made_once() {
    let brain = Brain::start();
    let units = [proximity(), infrared(), servo().with_group(1)];
    let first = connection(brain.zenoh, "first", &units).unwrap();
    let accepted = first.registration();
    // All but the one of the proximity sensor, which the genome has
    let missing = (0u8..).zip(&accepted.areas).filter(|(_, area)| area.unit != 0).map(|(place, _)| place);
    let made: Vec<u8> = accepted.created.iter().map(|(place, _)| *place).collect();
    assert_eq!(made, missing.collect::<Vec<_>>());
    first.close();

    let again = connection(brain.zenoh, "again", &units).unwrap();
    assert!(again.registration().created.is_empty());
    again.close();
    stop_brain(brain.worker);
}

#[test]
fn nothing_is_made_for_a_registration_that_is_refused() {
    let brain = Brain::start();
    let refused = |units: &[CorticalUnitSpawnRequest]| match connection(brain.zenoh, "refused", units) {
        Err(ConnectionError::Refused(refusal)) => refusal,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted"),
    };
    let feeds = connection(brain.zenoh, "feeds", &[proximity()]).unwrap();
    assert!(matches!(refused(&[infrared(), proximity()]), RegistrationRefusal::SensorInUse { unit: 1, .. }));
    let shorter = proximity().with_channel_size(0, [1, 1, 10]).unwrap();
    assert!(matches!(refused(&[infrared(), shorter]), RegistrationRefusal::SizeDiffers(_)));
    // Had one of the refused made it, it would not be listed here
    let after = connection(brain.zenoh, "after", &[infrared()]).unwrap();
    assert_eq!(after.registration().created.len(), 1);
    after.close();
    feeds.close();
    stop_brain(brain.worker);
}

/// An agent waits some seconds for its answer, so the pause for many areas has to fit in that
#[test]
fn many_areas_are_made_within_the_wait_of_an_agent() {
    let brain = Brain::start();
    let units: Vec<_> = (1..=16)
        .flat_map(|group| {
            [
                infrared().with_group(group),
                CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)).with_group(group),
            ]
        })
        .collect();
    let start = Instant::now();
    let many = connection(brain.zenoh, "many", &units).unwrap();
    println!("{} areas made in {:?}", many.registration().created.len(), start.elapsed());
    assert_eq!(many.registration().created.len(), 32);
    many.close();
    stop_brain(brain.worker);
}

fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("the server accepts connections");
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a status line");
    let text = response.split_once("\r\n\r\n").map_or("", |(_, body)| body.trim());
    (status, serde_json::from_str(text).unwrap_or_else(|_| json!(text)))
}

/// Registrations as the old core took them, with one sensor of each given kind, group and number of voxels
fn old_devices(sensors: &[(&str, u16, u32)]) -> Value {
    let mut inputs = serde_json::Map::new();
    for (kind, group, voxels) in sensors {
        let channel = json!({"friendly_name": null, "device_properties": {}, "channel_index_override": null, "pipeline_stages": []});
        let unit = json!({
            "friendly_name": null,
            "cortical_unit_index": group,
            "io_configuration_flags": {"frame_change_handling": "Absolute", "percentage_neuron_positioning": "Linear"},
            "device_grouping": [channel],
        });
        inputs.insert((*kind).to_string(), json!([[unit, {"Percentage": [{"value": voxels}, "Linear", false, "D1"]}]]));
    }
    json!({"input_units_and_encoder_properties": inputs, "output_units_and_decoder_properties": {}, "feedbacks": {}})
}

/// The devices as the brain writes them, which also says what was left to the defaults
fn as_written(devices: &Value) -> LegacyRegistration {
    let registration: LegacyRegistration = serde_json::from_value(devices.clone()).unwrap();
    let import = registration.units();
    assert!(import.refused.is_empty(), "{:?}", import.refused);
    let units: Vec<AgentUnit> = import.units.into_iter().map(|read| read.unit).collect();
    LegacyRegistration::from_units(&units)
}

fn area_count(address: SocketAddr) -> usize {
    let (status, body) = call(address, "GET", "/v1/cortical_area/cortical_area/geometry", None);
    assert_eq!(status, 200, "{body}");
    body.as_object().unwrap().len()
}

/// What is kept is passed to the thread that answers the reads, so it shows shortly after the reply
fn assert_kept(address: SocketAddr, agent: &str, devices: &Value) {
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", &format!("/v1/agent/{agent}/device_registrations"), None);
        if status == 200 && as_written(&body["device_registrations"]) == as_written(devices) {
            return;
        }
        assert!(start.elapsed() < LIMIT, "{status} {body}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Both reads give the same
fn assert_read_back(address: SocketAddr, agent: &str, devices: &Value) {
    let start = Instant::now();
    loop {
        let (_, one) = call(address, "GET", &format!("/v1/agent/{agent}/device_registrations"), None);
        let (_, all) = call(address, "GET", "/v1/agent/capabilities/all?include_device_registrations=true", None);
        if one["device_registrations"] == *devices && all[agent]["device_registrations"] == *devices {
            return;
        }
        assert!(start.elapsed() < LIMIT, "{one} {all}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn areas_made_for_on_and_off_take_and_give_values() {
    let (zenoh, rest) = (free_address(), free_address());
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
    let areas = || call(rest, "GET", "/v1/cortical_area/cortical_area/geometry", None).1;
    let units = [Unit::Sensor(SensorUnit::DigitalGpio), Unit::Motor(MotorUnit::DigitalGpioOutput)].map(CorticalUnitSpawnRequest::new);
    let before = areas();
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("switches"), id("switches"), &units, SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    let made: Vec<_> = areas().as_object().unwrap().clone().into_iter().filter(|(id, _)| before.get(id).is_none()).collect();
    assert_eq!(made.len(), 2, "{made:?}");
    let (output, _) = made.iter().find(|(_, area)| area["cortical_group"] == "OPU").expect("an output");

    agent.set_sensor_on(0, 0, 0, true).unwrap();
    agent.send_confirmed(LIMIT).unwrap();

    let click = json!({"stimulation_payload": {output: [[0, 0, 0]]}});
    let (status, reply) = call(rest, "POST", "/v1/agent/manual_stimulation", Some(&click));
    assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
    let start = Instant::now();
    while agent.read_on(1, 0) != Some(true) {
        next_burst(&mut agent);
        assert!(start.elapsed() < LIMIT, "never on");
    }
    agent.disconnect();
    stop_brain(worker);
}

#[test]
fn areas_made_for_sound_text_and_a_pose_take_and_give_values() {
    let (zenoh, rest) = (free_address(), free_address());
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
    let areas = || call(rest, "GET", "/v1/cortical_area/cortical_area/geometry", None).1;
    let units = [
        Unit::Sensor(SensorUnit::AudioInput),
        Unit::Sensor(SensorUnit::TextInput),
        Unit::Motor(MotorUnit::AudioOutput),
        Unit::Motor(MotorUnit::PoseEstimation),
    ]
    .map(CorticalUnitSpawnRequest::new);
    let before = areas();
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("kinds"), id("kinds"), &units, SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    let made: Vec<_> = areas().as_object().unwrap().clone().into_iter().filter(|(id, _)| before.get(id).is_none()).collect();
    assert_eq!(made.len(), 4, "{made:?}");

    agent.set_sensor_spectrum(0, 0, 0, &[SpectrumColumn { magnitude: 1.0, phase_step: 0 }; 513]).unwrap();
    agent.set_sensor_token(1, 0, 0, 1).unwrap();
    agent.send_confirmed(LIMIT).unwrap();

    let clicks: serde_json::Map<_, _> =
        made.iter().filter(|(_, area)| area["cortical_group"] == "OPU").map(|(id, _)| (id.clone(), json!([[0, 0, 0]]))).collect();
    assert_eq!(clicks.len(), 2, "{made:?}");
    let click = json!({"stimulation_payload": clicks});
    let (status, reply) = call(rest, "POST", "/v1/agent/manual_stimulation", Some(&click));
    assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
    let (mut heard, mut posed) = (false, false);
    let start = Instant::now();
    while !(heard && posed) {
        next_burst(&mut agent);
        heard |= agent.motor_spectrum(2, 0).is_some_and(|columns| columns.iter().any(|column| column.magnitude > 0.0));
        posed |= agent.read_pose(3, 0).is_some_and(|joints| joints.iter().any(Option::is_some));
        assert!(start.elapsed() < LIMIT, "heard {heard}, posed {posed}");
    }
    agent.disconnect();
    stop_brain(worker);
}

#[test]
fn old_registrations_over_rest_make_areas_and_are_kept() {
    let (zenoh, rest) = (free_address(), free_address());
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
    let start = Instant::now();
    while call(rest, "GET", "/v1/burst_engine/status", None).1["active"] != json!(true) {
        assert!(start.elapsed() < LIMIT, "the engine never answered");
        std::thread::sleep(Duration::from_millis(5));
    }
    let before = area_count(rest);

    let first = old_devices(&[("Infrared", 3, 10)]);
    let body = json!({"agent_id": "rest-agent", "capabilities": {"device_registrations": first, "motor": {"rate_hz": 10.0}}});
    let (status, reply) = call(rest, "POST", "/v1/agent/register", Some(&body));
    assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
    let made = reply["created"].as_array().unwrap().len();
    assert!(made > 0, "{reply}");
    assert_eq!(area_count(rest), before + made);
    assert_kept(rest, "rest-agent", &first);

    let second = old_devices(&[("Infrared", 4, 10)]);
    let body = json!({"device_registrations": second});
    let (status, reply) = call(rest, "POST", "/v1/agent/rest-agent/device_registrations", Some(&body));
    assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
    let made_again = reply["created"].as_array().unwrap().len();
    assert!(made_again > 0, "{reply}");
    assert_eq!(area_count(rest), before + made + made_again);
    assert_kept(rest, "rest-agent", &second);

    // What programs use of the old form comes back, also after being edited and saved again. As a window saves it, for
    // an agent that is connected, which capabilities/all lists
    let wired = connection(zenoh, "wired", &[proximity()]).unwrap();
    let mut named = second.clone();
    let unit = &mut named["input_units_and_encoder_properties"]["Infrared"][0];
    unit[0]["friendly_name"] = json!("Range");
    unit[0]["device_grouping"][0]["friendly_name"] = json!("Left");
    unit[0]["device_grouping"][0]["device_properties"] = json!({
        "joint_name": {"type": "String", "value": "neck"}, "source_entity": {"type": "String", "value": "eye"},
        "actuator_name": {"type": "String", "value": "tendon"}
    });
    unit[0]["device_grouping"][0]["physical_range"] = json!({"value_at_0": 0.02, "value_at_1": 1.5, "unit": "m"});
    // Every key that FEAGI writes, as it writes it
    unit[0]["io_configuration_flags"]["sensory_hold_last_frame"] = json!(true);
    named["feedbacks"] = json!({"registered_feedbacks": []});
    for edit in ["Left", "Right"] {
        named["input_units_and_encoder_properties"]["Infrared"][0][0]["device_grouping"][0]["friendly_name"] = json!(edit);
        // What it doesn't know is left out, and refuses nothing
        let mut sent = named.clone();
        sent["a_key_nobody_knows"] = json!([2.5, null]);
        sent["input_units_and_encoder_properties"]["Infrared"][0][0]["device_grouping"][0]["device_properties"]["mount"] = json!("front");
        let (status, reply) = call(rest, "POST", &format!("/v1/agent/{}/device_registrations", uuid_text("wired")), Some(&json!({"device_registrations": sent})));
        assert_eq!(status, 200, "{reply}");
        assert_read_back(rest, &uuid_text("wired"), &named);
        // What the window sends is what it read
        let (_, read) = call(rest, "GET", &format!("/v1/agent/{}/device_registrations", uuid_text("wired")), None);
        named = read["device_registrations"].clone();
    }
    wired.close();
    // The other agent's is as it was
    assert_kept(rest, "rest-agent", &second);

    // The first sensor has another size than its area, and the second one has no area
    let wrong = old_devices(&[("Infrared", 3, 20), ("Shock", 1, 10)]);
    let body = json!({"device_registrations": wrong});
    let (status, reply) = call(rest, "POST", "/v1/agent/rest-agent/device_registrations", Some(&body));
    assert_eq!(status, 409, "{reply}");
    assert!(!reply["error_data"].as_array().unwrap().is_empty(), "{reply}");
    assert_eq!(area_count(rest), before + made + made_again);
    assert_kept(rest, "rest-agent", &second);
    stop_brain(worker);
}

#[test]
fn a_motor_rate_of_no_brain_is_refused_over_rest_and_makes_nothing() {
    let (_, rest, worker) = start_rest_brain();
    let before = area_count(rest);
    // A unit whose area the brain doesn't have
    let unit = AgentUnit { request: proximity(), name: None, step: None, described_channels: Vec::new() };
    for rate in [-1, 0] {
        let body = json!({"agent_id": "trial", "units": [unit], "motor_rate_hz": rate});
        let (status, reply) = call(rest, "POST", "/v1/agent/register", Some(&body));
        assert_ne!(status, 200, "{reply}");
        assert!(reply.to_string().contains("The motor rate must be above zero and at most the FEAGI refresh rate"), "{reply}");
    }
    assert_eq!(area_count(rest), before);
    stop_brain(worker);
}

#[test]
fn areas_made_over_rest_are_called_as_the_program_named_the_unit() {
    let (_, rest, worker) = start_rest_brain();
    let register = |group, name| {
        let mut devices = old_devices(&[("Infrared", group, 10)]);
        devices["input_units_and_encoder_properties"]["Infrared"][0][0]["friendly_name"] = json!(name);
        let body = json!({"agent_id": "names", "capabilities": {"device_registrations": devices}});
        let (status, reply) = call(rest, "POST", "/v1/agent/register", Some(&body));
        assert_eq!(status, 200, "{reply}");
        reply["created"][0]["name"].clone()
    };
    assert_eq!(register(3, "Front eye"), json!("Front eye"));
    // One that can't be used is left out
    assert_eq!(register(4, "Front\neye"), json!("Infrared Sensor-4-0"));
    stop_brain(worker);
}

#[test]
fn what_an_agent_says_about_its_units_names_new_areas_and_is_read_over_rest() {
    let (zenoh, rest, worker) = start_rest_brain();
    let arm = servo().with_group(7).with_channels(2.try_into().unwrap());
    let unit = |name| {
        DescriptionRecord::Unit(UnitDescription {
            unit: 1,
            name: Some(name),
            step: Some(CommandStep::new(0.05).unwrap()),
        })
    };
    let elbow = DescriptionRecord::Channel(ChannelDescription {
        unit: 1,
        channel: 1,
        joint: Some("elbow"),
        range: Some(PhysicalRange::new(-0.05, 1.5, "rad").unwrap()),
        ..ChannelDescription::default()
    });
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("arm"), id("arm"), &[proximity(), arm], SafeStop::LeftToController).unwrap();
    assert!(agent.describe(&[unit("Left\narm")]).is_err());
    agent.describe(&[elbow, unit("Left arm")]).unwrap();
    next_burst(&mut agent);
    let (_, names) = call(rest, "GET", "/v1/cortical_area/cortical_id_name_mapping", None);
    let names: Vec<_> = names.as_object().unwrap().values().filter_map(Value::as_str).collect();
    assert!(["Left arm-0", "Left arm-1", "Left arm Speed"].iter().all(|name| names.contains(name)), "{names:?}");
    let (_, read) = call(rest, "GET", &format!("/v1/agent/{}/device_registrations", uuid_text("arm")), None);
    let arm = &read["device_registrations"]["output_units_and_decoder_properties"]["PositionalServo"][0];
    assert_eq!((&arm[0]["friendly_name"], &arm[1]["PositionalServoTargetSpeed"][3]), (&json!("Left arm"), &json!(0.05)));
    let elbow = &arm[0]["device_grouping"][1];
    assert_eq!(elbow["device_properties"]["joint_name"]["value"], json!("elbow"));
    assert_eq!(elbow["physical_range"], json!({"value_at_0": -0.05, "value_at_1": 1.5, "unit": "rad"}));
    agent.disconnect();

    let units = heapless::Vec::from_slice(&[proximity()]).unwrap();
    let open = |description: &[u8]| Connection::open_described(network(zenoh), test_uuid("parts"), &id("parts"), &units, &heapless::Vec::new(), None, description);
    // A kind, its length and what it holds. The first may be left out, the second not, and the third is a unit cut off
    let skipped = open(&[5, 1, 0]).unwrap();
    assert_eq!(skipped.registration().skipped_kinds, 1 << 5);
    skipped.close();
    let refused = |description| open(description).err().unwrap().to_string();
    assert!(refused(&[32, 1, 0]).starts_with("This agent can't connect to FEAGI, because it needs something"));
    assert!(refused(&[0, 1, 0]).starts_with("This agent can't connect to FEAGI, because part of its description can't be read"));
    stop_brain(worker);
}

#[test]
fn a_gaze_registers_with_a_plane_centre_and_with_two_deep_columns() {
    let brain = Brain::start();
    for (agent, group, centre) in [("plane", 0, [8, 8, 1]), ("deep", 1, [2, 1, 10])] {
        let gaze = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
            .with_group(group)
            .with_channel_size(0, centre)
            .unwrap();
        let connection = connection(brain.zenoh, agent, &[gaze]).unwrap();
        assert_eq!(connection.registration().areas[0].size, centre);
        connection.close();
    }
    stop_brain(brain.worker);
}

/// The old settings say neither the planes of a gaze nor the depth of a rotary motor
#[test]
fn a_saved_agent_keeps_the_sizes_the_old_form_cannot_say() {
    let (zenoh, rest, worker) = start_rest_brain();
    let motor = |motor, area, size| CorticalUnitSpawnRequest::new(Unit::Motor(motor)).with_channel_size(area, size).unwrap();
    let units = [motor(MotorUnit::Gaze, 0, [16, 16, 1]), motor(MotorUnit::RotaryMotor, 0, [1, 1, 20])];
    let wired = connection(zenoh, "wired", &units).unwrap();
    let path = &format!("/v1/agent/{}/device_registrations", uuid_text("wired"));
    let before = area_count(rest);
    let (_, read) = call(rest, "GET", path, None);
    let mut devices = read["device_registrations"].clone();
    let (status, reply) = call(rest, "POST", path, Some(&json!({ "device_registrations": devices })));
    assert_eq!((status, area_count(rest)), (200, before), "{reply}");
    // The depth of its second area can be said, so a change counts
    devices["output_units_and_decoder_properties"]["Gaze"][0][1]["GazeProperties"][1]["value"] = json!(5);
    let (status, reply) = call(rest, "POST", path, Some(&json!({ "device_registrations": devices })));
    assert_eq!(status, 409, "{reply}");
    assert_eq!(reply["error_data"].as_array().unwrap().len(), 1, "{reply}");
    wired.close();
    stop_brain(worker);
}

/// Sixteen sensors of each of two kinds, none of which the genome has
fn many_sensors(agent: &str) -> Value {
    let sensors: Vec<_> = (1..=16).flat_map(|group| [("Infrared", group, 10), ("Shock", group, 10)]).collect();
    json!({"agent_id": agent, "capabilities": {"device_registrations": old_devices(&sensors)}})
}

fn start_rest_brain() -> (SocketAddr, SocketAddr, DesignerBrainServerWorker) {
    let (zenoh, rest) = (free_address(), free_address());
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
    let start = Instant::now();
    while call(rest, "GET", "/v1/burst_engine/status", None).1["active"] != json!(true) {
        assert!(start.elapsed() < LIMIT, "the engine never answered");
        std::thread::sleep(Duration::from_millis(5));
    }
    (zenoh, rest, worker)
}

fn register_over_rest(rest: SocketAddr, body: Value) -> std::thread::JoinHandle<(u16, Value)> {
    std::thread::spawn(move || call(rest, "POST", "/v1/agent/register", Some(&body)))
}

/// Asks only that the agent is served, not that other REST calls are answered meanwhile
#[test]
fn an_agent_is_still_served_after_a_registration_over_rest() {
    let (zenoh, rest, worker) = start_rest_brain();
    let mut agent = new_agent(zenoh, "flows");
    next_burst(&mut agent);
    let (status, reply) = register_over_rest(rest, many_sensors("other")).join().unwrap();
    assert_eq!(status, 200, "{reply}");
    agent.set_sensor(PROXIMITY, 0, 0, &[0.5]).unwrap();
    agent.send();
    assert_eq!(next_burst(&mut agent).refused, None);
    agent.disconnect();
    stop_brain(worker);
}

#[test]
fn registrations_over_rest_that_come_together_are_all_answered() {
    let (_, rest, worker) = start_rest_brain();
    let one = register_over_rest(rest, many_sensors("one"));
    let two = register_over_rest(rest, many_sensors("two"));
    for registration in [one, two] {
        let (status, reply) = registration.join().unwrap();
        assert_eq!(status, 200, "{reply}");
    }
    stop_brain(worker);
}

/// The server closes its open connections when it stops, so the health check may be cut off. The brain stops either way
#[test]
fn a_brain_stops_while_a_health_check_waits_for_a_busy_genome_manager() {
    let (zenoh, rest) = (free_address(), free_address());
    // Slow, as making areas waits for a burst, and the genome manager with it
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(2.0), true);
    let mut agent = new_agent(zenoh, "flows");
    next_burst(&mut agent);
    // Right after a burst, so that the next one is a whole period away
    while !matches!(agent.next_event(Duration::ZERO), AgentEvent::Nothing) {}
    next_burst(&mut agent);
    std::thread::spawn(move || connection(zenoh, "makes", &[infrared()]).map(Connection::close));
    std::thread::sleep(Duration::from_millis(50));

    let health = std::thread::spawn(move || call(rest, "GET", "/v1/system/health_check", None));
    std::thread::sleep(Duration::from_millis(20));
    let start = Instant::now();
    stop_brain(worker);
    let _ = health.join();
    assert!(start.elapsed() < LIMIT, "stopping took {:?}", start.elapsed());
}

/// Whether it is answered or cut off depends on how far it got. The brain stops either way
#[test]
fn a_brain_stops_while_a_registration_over_rest_waits() {
    let (_, rest, worker) = start_rest_brain();
    let registration = register_over_rest(rest, many_sensors("cut off"));
    std::thread::sleep(Duration::from_millis(5));
    let start = Instant::now();
    stop_brain(worker);
    let _ = registration.join();
    assert!(start.elapsed() < LIMIT, "stopping took {:?}", start.elapsed());
}

#[path = "pose_identity.rs"]
mod pose_identity;

#[path = "display_only.rs"]
mod display_only;
