//! Reads of the old interface that had no route, asked of the real designer brain server
#![cfg(feature = "runtime_feagi_design_server")]

#[path = "common/ports.rs"]
mod ports;

use ports::free_address;
use feagi_core::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_core::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_core::feagi_basis::target_frequency::TargetFrequency;
use feagi_core::connectome::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_core::interop::transport::zenoh::zenoh_reached_at::ZenohReachedAt;
use feagi_core::runtimes::brain_server::request_network::{AdvertisedAddress, AdvertisedAddresses};
use feagi_core::genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_core::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_core::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_core::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

type FIQ = FeagiIndexQuantizationLegacy;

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
    start_server_told(AdvertisedAddresses::default())
}

fn start_server_told(advertised_addresses: AdvertisedAddresses) -> (DesignerBrainServerWorker, SocketAddr) {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: true,
        zenoh_configuration: zenoh.build().unwrap(),
        advertised_addresses,
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
        data_folder: None, built_in_genomes: Default::default(),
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

    let mut total = 0;
    for id in areas.keys() {
        let memory = get(&format!("/v1/cortical_area/{id}/memory_usage"))["memory_bytes"].as_u64().unwrap();
        assert_eq!(memory % 48, 0, "{id}");
        total += memory / 48;
    }
    // Calls that no program uses are not in the old form
    assert_eq!(get("/v1/connectome/neuron_count"), json!({"count": total}));
    let (status, body) = call(address, "GET", "/v1/cortical_area/nothing/memory_usage", None);
    assert_eq!(status, 400, "{body}");

    assert_eq!(
        get("/v1/system/cortical_area_types"),
        json!({"types": ["Sensory", "Motor", "Custom", "Memory", "Core"]})
    );
    assert_eq!(get("/v1/system/beacon/subscribers"), json!({"subscribers": []}));
    for path in ["/v1/cortical_area/ipu/list", "/v1/morphology/list", "/v1/genome/timestamp"] {
        assert_eq!(call(address, "GET", path, None).0, 404, "{path}");
    }
}

/// The sections of the ways to connect that this FEAGI does not have
fn without_addresses(mut reply: Value) -> Value {
    for section in ["zmq", "websocket", "shm", "udp", "bluetooth"] {
        assert_eq!(reply[section], json!({"enabled": false}), "{section}");
    }
    assert_eq!(
        reply["stream_status"],
        json!({"zmq_control_started": false, "zmq_data_streams_started": false, "websocket_started": false})
    );
    json!({"api": reply["api"].take(), "zenoh": reply["zenoh"].take()})
}

fn connection_info(address: SocketAddr) -> Value {
    let (status, body) = call(address, "GET", "/v1/network/connection_info", None);
    assert_eq!(status, 200, "{body}");
    // A program reads the zenoh section as the type the core offers
    let zenoh: ZenohReachedAt = serde_json::from_value(body["zenoh"].clone()).expect("the section is read");
    assert_eq!(serde_json::to_value(zenoh).unwrap(), body["zenoh"]);
    without_addresses(body)
}

#[cfg(feature = "old-formats")]
#[test]
fn connection_info_says_the_addresses_the_program_gave() {
    let at = |host: &str, port| Some(AdvertisedAddress { host: host.to_string(), port });
    let (_brain, address) = start_server_told(AdvertisedAddresses { rest_api: at("brain.local", 8000), zenoh: at("fd00::1", 7446) });
    let mut told = connection_info(address);
    // Only a server built with the API documentation pages has an address for them
    let swagger_url = told["api"].as_object_mut().unwrap().remove("swagger_url");
    assert_eq!(
        swagger_url,
        cfg!(feature = "rest_swagger_ui").then(|| json!("http://brain.local:8000/swagger-ui/feagi-server.html"))
    );
    assert_eq!(
        told,
        json!({
            "api": {"enabled": true, "base_url": "http://brain.local:8000", "host": "brain.local", "port": 8000},
            "zenoh": {"enabled": true, "host": "fd00::1", "port": 7446, "endpoint": "ws/[fd00::1]:7446"},
        })
    );
}

#[cfg(feature = "old-formats")]
#[test]
fn connection_info_names_no_address_it_was_not_given() {
    let (_brain, address) = start_server();
    assert_eq!(
        connection_info(address),
        json!({
            "api": {"enabled": true, "base_url": null, "host": null, "port": null},
            "zenoh": {"enabled": true, "host": null, "port": null, "endpoint": null,
                "note": "Programs can't find FEAGI's live data. Its address wasn't set when FEAGI started"},
        })
    );
}
