//! The calls whose replies the old interface did not wrap in an object, asked of the real designer brain server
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
fn replies_are_not_wrapped_where_the_old_interface_did_not() {
    let (_brain, address) = start_server();
    let get = |path: &str| {
        let (status, body) = call(address, "GET", path, None);
        assert_eq!(status, 200, "{path}: {body}");
        body
    };

    for path in [
        "/v1/cortical_area/ipu",
        "/v1/cortical_area/opu",
        "/v1/cortical_area/cortical_types",
        "/v1/region/regions",
        "/v1/cortical_mapping/mapping_list",
        "/v1/morphology/morphology_types",
        "/v1/modulator/types",
    ] {
        assert!(get(path).is_array(), "{path}: {}", get(path));
    }
    for path in [
        "/v1/cortical_area/cortical_id_name_mapping",
        "/v1/cortical_area/cortical_visibility",
        "/v1/region/region_titles",
        "/v1/morphology/list/types",
    ] {
        let body = get(path);
        assert!(
            body.is_object()
                && body
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|key| key != "mapping" && key != "visibility" && key != "titles" && key != "types"),
            "{path}: {body}"
        );
    }
    let locations = get("/v1/cortical_area/cortical_locations_2d");
    assert!(locations.get("locations").is_none(), "{locations}");
    let mappings = get("/v1/connectome/properties/mappings");
    assert!(mappings.get("mappings").is_none(), "{mappings}");

    for path in ["/v1/connectome/synapse_count", "/v1/burst_engine/burst_counter"] {
        assert!(get(path).is_u64(), "{path}: {}", get(path));
    }
    assert_eq!(get("/v1/burst_engine/simulation_timestep"), json!(0.001));
    assert_eq!(get("/v1/connectome/properties/dimensions"), json!([0, 0, 0]));
    for path in [
        "/v1/connectome/paths",
        "/v1/connectome/path",
        "/v1/connectome/area_neurons",
        "/v1/connectome/cortical_areas/list/transforming",
        "/v1/genome/circuits",
        "/v1/neuroplasticity/transforming",
    ] {
        assert_eq!(get(path), json!([]), "{path}");
    }
    for path in [
        "/v1/genome/timestamp",
        "/v1/genome/genome_number",
        "/v1/neuroplasticity/plasticity_queue_depth",
    ] {
        assert_eq!(get(path), json!(0), "{path}");
    }
    assert!(get("/v1/system/cortical_area_visualization_skip_rate").is_u64());
    assert!(get("/v1/system/cortical_area_visualization_suppression_threshold").is_u64());
    assert!(get("/v1/system/version").is_string());
    assert!(get("/v1/system/versions")["feagi"].is_string());
    assert!(get("/v1/agent/list").is_array());

    let (status, body) = call(
        address,
        "POST",
        "/v1/morphology/morphology_usage",
        Some(&json!({"morphology_name": "projector"})),
    );
    assert!(status == 200 && body.is_array(), "{status} {body}");
    let (status, body) = call(
        address,
        "POST",
        "/v1/cortical_mapping/mapping_properties",
        Some(&json!({"src_cortical_area": "X19fcG93ZXI=", "dst_cortical_area": "X19fcG93ZXI="})),
    );
    assert_eq!((status, body), (200, json!([])));

    // Renamed and deleted with no body in the reply
    let (status, body) = call(
        address,
        "POST",
        "/v1/modulator/modulator?modulator_id=Gate",
        Some(&json!({"type": "synaptic.gate", "magnitude_percent": 100.0, "effect_duration_bursts": 3, "rest_bursts": 0, "graded": false})),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        call(
            address,
            "PUT",
            "/v1/modulator/rename",
            Some(&json!({"old_modulator_id": "Gate", "new_modulator_id": "Door"}))
        ),
        (200, json!(""))
    );
    assert_eq!(
        call(address, "DELETE", "/v1/modulator/modulator?modulator_id=Door", None),
        (200, json!(""))
    );

    // A refusal keeps its body whatever the shape of the reply
    let (status, body) = call(
        address,
        "PUT",
        "/v1/modulator/rename",
        Some(&json!({"old_modulator_id": "none", "new_modulator_id": "other"})),
    );
    assert!(status == 404 && body["message"].is_string(), "{status} {body}");
}
