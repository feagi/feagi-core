//! Reads of the old interface that had no route, asked of the real designer brain server
#![cfg(feature = "runtime_feagi_design_server")]

use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

type FIQ = FeagiIndexQuantizationLegacy;

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

/// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("response has a status line");
    let text = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim().to_string())
        .unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn start_server() -> (DesignerBrainServerWorker, SocketAddr) {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    (brain, address)
}

#[test]
fn lists_and_counts_are_read_as_before() {
    let (_brain, address) = start_server();
    let get = |path: &str| {
        let (status, body) = call(address, "GET", path, None);
        assert_eq!(status, 200, "{path}: {body}");
        body
    };
    let areas = get("/v1/connectome/cortical_areas/list/detailed");
    let areas = areas.as_object().unwrap();

    assert_eq!(get("/v1/cortical_area/ipu/list"), get("/v1/cortical_area/ipu"));
    assert_eq!(get("/v1/cortical_area/opu/list"), get("/v1/cortical_area/opu"));

    let mapping = get("/v1/cortical_area/cortical_idx_mapping");
    let mut indices: Vec<u64> = mapping.as_object().unwrap().values().map(|index| index.as_u64().unwrap()).collect();
    indices.sort_unstable();
    assert_eq!(get("/v1/cortical_area/cortical_area_index_list"), json!(indices));
    assert_eq!(mapping.as_object().unwrap().len(), areas.len());

    let summary = get("/v1/connectome/cortical_areas/list/summary");
    assert_eq!(summary.as_array().unwrap().len(), areas.len());
    for area in summary.as_array().unwrap() {
        assert_eq!(area["cortical_name"], areas[area["cortical_id"].as_str().unwrap()]["cortical_name"]);
    }

    let mut total = 0;
    for id in areas.keys() {
        let count = get(&format!("/v1/cortical_area/{id}/neuron_count")).as_u64().unwrap();
        assert_eq!(get(&format!("/v1/cortical_area/{id}/memory_usage")), json!({"memory_bytes": count * 48}));
        total += count;
    }
    assert_eq!(get("/v1/connectome/neuron_count"), json!(total));
    let (status, body) = call(address, "GET", "/v1/cortical_area/nothing/neuron_count", None);
    assert_eq!(status, 400, "{body}");

    let names = get("/v1/morphology/list");
    assert!(names.as_array().unwrap().contains(&json!("Projector")), "{names}");

    assert_eq!(
        get("/v1/system/cortical_area_types"),
        json!(["Sensory", "Motor", "Custom", "Memory", "Core"])
    );
    assert_eq!(get("/v1/system/beacon/subscribers"), json!([]));
}
