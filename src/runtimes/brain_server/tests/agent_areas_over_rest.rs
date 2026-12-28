//! The calls about agents and their areas, against the real brain server over HTTP. The answers of the two old calls are compared
//! with the form the old interface gave them

use super::ports;

use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::test_files::owned_file;
use crate::feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use crate::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use core::time::Duration;
use ports::free_address;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Instant;

const MOTOR_AGENT: &str = "01010101-0101-0101-0101-010101010101";
const SENSOR_AGENT: &str = "02020202-0202-0202-0202-020202020202";

/// Sends one request with these bytes as the body. Gives the status and the body of the reply
fn send(address: SocketAddr, method: &str, path: &str, content_type: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let end = response.windows(4).position(|part| part == b"\r\n\r\n").expect("a head");
    let status = std::str::from_utf8(&response[9..12]).unwrap().parse().unwrap();
    (status, response.split_off(end + 4))
}

fn call(address: SocketAddr, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let (status, reply) = send(address, method, path, "application/json", body.as_bytes());
    let text = String::from_utf8_lossy(&reply).trim().to_string();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn refusal(code: u16, message: &str) -> Value {
    json!({"code": code, "message": message})
}

fn start() -> (DesignerBrainServerWorker, SocketAddr) {
    let genome = GenomeStorageLiteOrFull::<FeagiIndexQuantizationLegacy>::from_file_bytes(&owned_file()).unwrap();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: true,
        zenoh_configuration: zenoh.build().unwrap(),
        advertised_addresses: Default::default(),
        initial_genome: genome,
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
    };
    let brain = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let started = Instant::now();
    while call(address, "GET", "/v1/connectome/agent_areas", None).0 != 200 {
        assert!(started.elapsed() < Duration::from_secs(30), "the brain does not start: {:?}", call(address, "GET", "/v1/connectome/agent_areas", None));
        std::thread::sleep(Duration::from_millis(5));
    }
    (brain, address)
}

fn stop(mut brain: DesignerBrainServerWorker) {
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

fn strings(value: &Value) -> Vec<&str> {
    value.as_array().unwrap().iter().map(|entry| entry.as_str().unwrap()).collect()
}

#[test]
fn the_old_calls_answer_as_the_old_interface_did() {
    let (brain, address) = start();
    let (status, own) = call(address, "GET", "/v1/connectome/agent_areas", None);
    assert_eq!(status, 200);
    let area = |agent: usize| own["agents"][agent]["units"][0]["cortical_area_ids"][0].clone();
    let (motor_area, sensor_area) = (area(0), area(1));
    let (_, mappings) = call(address, "GET", "/v1/connectome/properties/mappings", None);

    let (status, plates) = call(address, "GET", "/v1/connectome/io_plates", None);
    assert_eq!(status, 200, "{plates}");
    let anchor = plates["plates"][0]["anchor"].clone();
    let [x, y, z] = [0, 1, 2].map(|axis| anchor[axis].as_i64().unwrap());
    assert_eq!(
        plates,
        json!({
            "plates": [
                {"owner_agent_uuid": MOTOR_AGENT, "label": "Ümit's camera", "anchor": anchor, "input_area_ids": [],
                    "output_area_ids": [motor_area], "connected": false, "local_indexes": {}},
                {"owner_agent_uuid": SENSOR_AGENT, "label": "Ümit's camera", "anchor": [x + 100, y, z], "input_area_ids": [sensor_area],
                    "output_area_ids": [], "connected": false, "local_indexes": {}},
            ],
            "unassigned": {"input_area_ids": own["unowned_sensor_area_ids"], "output_area_ids": own["unowned_motor_area_ids"]},
        })
    );
    // The first plate is right of every sensor and motor area
    let (_, areas) = call(address, "GET", "/v1/connectome/cortical_areas/list/detailed", None);
    let io = areas.as_object().unwrap().values().filter(|area| area["cortical_group"] == "IPU" || area["cortical_group"] == "OPU");
    let right = io.map(|area| area["coordinates_3d"][0].as_i64().unwrap() + area["cortical_dimensions"][0].as_i64().unwrap()).max();
    assert_eq!(Some(x - 100), right);

    let moved = json!({"owner_agent_uuid": MOTOR_AGENT, "anchor": [0, 0, 0]});
    assert_eq!(
        call(address, "PUT", "/v1/connectome/io_plates/move", Some(moved)),
        (501, refusal(501, "Moving all areas of an agent together isn't possible yet. Move them one at a time"))
    );
    let unlock = |uuid: &str| call(address, "POST", "/v1/connectome/io_plates/unlock", Some(json!({"owner_agent_uuid": uuid})));
    assert_eq!(unlock("not-an-id"), (400, refusal(400, "This isn't a valid UUID. Check that it was copied in full")));
    assert_eq!(
        unlock("03030303-0303-0303-0303-030303030303"),
        (404, refusal(404, "FEAGI knows no agent with this UUID"))
    );
    assert_eq!(unlock(MOTOR_AGENT), (200, json!({"unlocked_area_ids": [motor_area], "removed_mapping_count": 0})));
    let (_, plates) = call(address, "GET", "/v1/connectome/io_plates", None);
    assert_eq!(plates["plates"].as_array().unwrap().len(), 1);
    assert!(strings(&plates["unassigned"]["output_area_ids"]).contains(&motor_area.as_str().unwrap()));
    // Every connection stays
    assert_eq!(call(address, "GET", "/v1/connectome/properties/mappings", None).1, mappings);
    stop(brain);
}

#[test]
fn forget_scope_and_the_file_to_share() {
    let (brain, address) = start();
    let (status, saved) = send(address, "GET", "/v1/genome/download", "application/json", b"");
    assert_eq!(status, 200);
    let (status, shared) = send(address, "GET", "/v1/genome/download_shared", "application/json", b"");
    assert_eq!(status, 200);
    let holds = |file: &[u8], part: &[u8]| file.windows(part.len()).any(|there| there == part);
    for part in [&[1u8; 16][..], &[2u8; 16][..], "Ümit's camera".as_bytes()] {
        assert!(holds(&saved, part) && !holds(&shared, part));
    }
    assert_eq!(send(address, "GET", "/v1/genome/download_shared", "application/json", b"").1, shared);

    let (_, mappings) = call(address, "GET", "/v1/connectome/properties/mappings", None);
    let kept = || call(address, "GET", "/v1/connectome/agent_areas", None).1["agents"].as_array().unwrap().len();
    // The answer of a load, and the agents the loaded brain has
    let load = |file: &[u8], query: &str| {
        let (status, body) = send(address, "POST", &format!("/v1/genome/upload{query}"), "application/octet-stream", file);
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, 200, "{body}");
        (body.get("agents_forgotten").cloned(), kept())
    };
    let scope = |scope: &str| call(address, "PUT", "/v1/connectome/io_plate_scope", Some(json!({"scope": scope})));
    let told = |name: &str| (200, json!({"scope": name, "dropped_plate_ids": []}));
    let forgotten_two = (Some(json!(2)), 0);

    let running = || call(address, "GET", "/v1/connectome/agent_areas", None).1["scope"].clone();
    // No scope told and none given
    assert_eq!(load(&saved, ""), (None, 2));
    assert_eq!(scope("  "), (400, refusal(400, "scope must not be empty")));
    // Telling another scope leaves the running brain as it is, and the next load forgets its agents
    assert_eq!(scope("there"), told("there"));
    assert_eq!((kept(), running()), (2, json!("here")));
    assert_eq!(load(&saved, ""), forgotten_two);
    assert_eq!(scope("here"), told("here"));
    assert_eq!(load(&saved, ""), (None, 2));
    // A scope given with a load replaces the told one
    assert_eq!(load(&saved, "?scope=elsewhere"), forgotten_two);
    assert_eq!(load(&saved, ""), forgotten_two);
    assert_eq!(load(&saved, "?scope=here"), (None, 2));
    assert_eq!(load(&saved, ""), (None, 2));
    // A shared copy has no scope that could differ, and no agents
    assert_eq!(load(&shared, "?scope=elsewhere"), (None, 0));
    // A brain without a scope gets the told one when it is loaded, not before
    assert_eq!(load(&shared, ""), (None, 0));
    assert_eq!(running(), json!("elsewhere"));
    assert_eq!(scope("here"), told("here"));
    assert_eq!(running(), json!("elsewhere"));
    assert_eq!(load(&shared, ""), (None, 0));
    assert_eq!(running(), json!("here"));
    assert_eq!(call(address, "GET", "/v1/connectome/properties/mappings", None).1, mappings);
    // Told without a brain
    let (status, _) = send(address, "POST", "/v1/genome/reset", "application/json", b"");
    assert_eq!(status, 200);
    assert_eq!(scope("there"), told("there"));
    assert_eq!(load(&saved, ""), forgotten_two);

    let forget = json!({"agent_uuid": MOTOR_AGENT});
    assert_eq!(
        call(address, "DELETE", "/v1/connectome/agent_areas", Some(forget)),
        (404, refusal(404, "FEAGI knows no agent with this UUID"))
    );
    assert_eq!(load(&saved, "?scope=here"), (None, 2));
    // Saving has to notice that an agent was forgotten
    let areas_number = || call(address, "GET", "/v1/system/health_check", None).1["cortical_areas_hash"].clone();
    let before = areas_number();
    let forget = json!({"agent_uuid": SENSOR_AGENT});
    let (status, forgotten) = call(address, "DELETE", "/v1/connectome/agent_areas", Some(forget));
    assert_eq!(status, 200, "{forgotten}");
    assert_eq!(forgotten["cortical_area_ids"].as_array().unwrap().len(), 1);
    let started = Instant::now();
    while areas_number() == before {
        assert!(started.elapsed() < Duration::from_secs(5), "the change number stays {before}");
        std::thread::sleep(Duration::from_millis(5));
    }
    stop(brain);
}
