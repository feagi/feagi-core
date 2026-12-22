//! Bodies as the old interface took them, sent to the real designer brain server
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
fn bodies_in_the_old_forms_are_taken() {
    let (_brain, address) = start_server();
    let done = |message: &str| (200, json!({"message": message}));

    // A call that reads nothing from its body takes any
    for path in [
        "/v1/burst_engine/hold",
        "/v1/burst_engine/resume",
        "/v1/burst_engine/stop",
        "/v1/burst_engine/start",
    ] {
        let (status, body) = call(address, "POST", path, Some(&json!({})));
        assert_eq!(status, 200, "{path}: {body}");
    }
    assert_eq!(
        call(address, "POST", "/v1/connectome/neurons/batch", Some(&json!([{"a": 1}]))),
        (200, json!({"processed": 0}))
    );
    assert_eq!(
        call(address, "POST", "/v1/cortical_mapping/batch_update", Some(&json!([{"a": "b"}]))),
        (200, json!({"message": "Batch update not yet implemented", "updated_count": 0}))
    );
    assert_eq!(
        call(address, "POST", "/v1/genome/append-file", Some(&Value::String("not a form".to_string()))),
        done("Not yet implemented")
    );
    let (status, body) = call(address, "POST", "/v1/training/reward/intensity", Some(&json!({"intensity": 1})));
    assert_eq!(
        (status, &body["message"]),
        (
            400,
            &json!("Reward strength is each Reward modulator's magnitude_percent; update the modulator")
        )
    );

    // A bare value, and the object
    assert_eq!(
        call(address, "PUT", "/v1/neuroplasticity/plasticity_queue_depth", Some(&json!(4))),
        done("Plasticity queue depth set to 4")
    );
    assert_eq!(
        call(address, "PUT", "/v1/neuroplasticity/plasticity_queue_depth", Some(&json!({"depth": 5}))),
        done("Plasticity queue depth set to 5")
    );
    let (status, all) = call(address, "GET", "/v1/cortical_area/cortical_area_id_list", None);
    assert_eq!(status, 200, "{all}");
    let (status, properties) = call(
        address,
        "POST",
        "/v1/cortical_area/multi/cortical_area_properties",
        Some(&json!(["X19fcG93ZXI="])),
    );
    assert!(status == 200 && properties.get("X19fcG93ZXI=").is_some(), "{status} {properties}");
    let (status, body) = call(address, "DELETE", "/v1/cortical_area/multi/cortical_area", Some(&json!([])));
    assert_eq!((status, &body["message"]), (400, &json!("The list is empty")));

    // The old names of the fields of a rename
    let (status, body) = call(
        address,
        "PUT",
        "/v1/morphology/rename",
        Some(&json!({"old_morphology_name": "none", "new_morphology_name": "other"})),
    );
    assert_eq!(status, 404, "{body}");
}
