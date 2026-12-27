//! The brain server without the old formats: they can be dropped, and a brain still uploads
#![cfg(all(feature = "runtime_feagi_design_server", not(feature = "old-formats")))]

#[path = "common/ports.rs"]
mod ports;

use core::time::Duration;
use feagi_core::connectome::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::feagi_basis::parallelism::block_on_thread;
use feagi_core::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_core::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_core::feagi_basis::target_frequency::TargetFrequency;
use feagi_core::genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_core::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_core::genome::genome_worker::genome_load::BuiltInGenomes;
use feagi_core::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_core::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_core::runtimes::brain_server::designer_brain_server::DesignerBrainServerWorkerBuilder;
use ports::free_address;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;

const WAIT_LIMIT: Duration = Duration::from_secs(60);

/// Sends one request, and gives the status and the body of the reply
fn call(address: SocketAddr, method: &str, path: &str, body: &[u8]) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    stream.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
    stream.write_all(body).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap_or_else(|error| panic!("no answer to {method} {path}: {error}"));
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a reply has a status line");
    (status, text.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default())
}

fn health(address: SocketAddr) -> Value {
    let (status, health) = call(address, "GET", "/v1/system/health_check", &[]);
    assert_eq!(status, 200, "{health}");
    serde_json::from_str(&health).unwrap()
}

fn loaded(address: SocketAddr) -> Value {
    let start = Instant::now();
    loop {
        let health = health(address);
        if health["genome_state"] == "loaded" {
            return health;
        }
        assert!(start.elapsed() < WAIT_LIMIT, "never loaded: {health}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_genome_file_uploads_and_an_old_genome_is_refused() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap()).export_as_storage_genome_lite();
    let genome = GenomeStorageLiteOrFull::Lite(genome);
    let file = genome.to_file_bytes().unwrap();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: genome,
        run_seed: 0,
        auto_create_missing_cortical_areas: true,
        advertised_addresses: Default::default(),
        data_folder: None,
        built_in_genomes: BuiltInGenomes::default(),
    };
    let mut worker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let areas = loaded(address)["cortical_area_count"].clone();

    let (status, reply) = call(address, "POST", "/v1/genome/upload", &file);
    assert_eq!(status, 200, "{reply}");
    assert!(reply.contains("cortical_area_count") && !reply.contains("conversion"), "{reply}");
    assert_eq!(loaded(address)["genome_num"], 2);

    // As long as a real one. A file shorter than a genome file's header is called damaged
    let old = format!(r#"{{"genome_title":"old","version":"2.1","blueprint":{{"name":"{}"}}}}"#, "a".repeat(256));
    for other in [old, "not a brain ".repeat(32)] {
        let (status, reply) = call(address, "POST", "/v1/genome/upload/file", other.as_bytes());
        assert_eq!(status, 400, "{reply}");
        assert!(reply.contains("NotAGenome"), "{reply}");
        let health = health(address);
        assert_eq!((&health["genome_num"], &health["cortical_area_count"]), (&Value::from(2), &areas), "{health}");
    }

    let (status, reply) = call(address, "POST", "/v1/genome/upload/file", &file);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(loaded(address)["genome_num"], 3);

    // The old names are none of the genome's
    for old in [r#""rate_modulated_leak":{"enabled":true}"#, r#""leak":0.5"#] {
        let edit = format!(r#"{{"cortical_id":"X19fcG93ZXI=",{old}}}"#);
        let (status, reply) = call(address, "PUT", "/v1/cortical_area/cortical_area", edit.as_bytes());
        assert!(status == 400 && reply.contains("FieldsNotSupported"), "{old}: {reply}");
    }
    let (status, reply) = call(address, "GET", "/v1/morphology/info/projector", &[]);
    assert!(status >= 400 && reply.contains("MorphologyNotFound"), "{status} {reply}");
    let (status, reply) = call(address, "GET", "/v1/morphology/info/Projector", &[]);
    assert_eq!(status, 200, "{reply}");
    for (name, expected) in [("projector", 400), ("Projector", 200)] {
        let rule = format!(r#"{{"morphology_id":"{name}","morphology_scalar":[1,1,1],"postSynapticCurrent_multiplier":1.0,"plasticity_flag":false}}"#);
        let mapping = format!(r#"{{"src_cortical_area":"X19fcG93ZXI=","dst_cortical_area":"X19fcG93ZXI=","mapping_string":[{rule}]}}"#);
        let (status, reply) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", mapping.as_bytes());
        assert_eq!(status, expected, "{name}: {reply}");
    }
    block_on_thread(worker.stop()).expect("the brain server stops");
    worker.join().expect("the brain server did not panic");
}
