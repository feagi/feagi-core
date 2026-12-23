//! The record of genome changes over HTTP against the real designer brain server
#![cfg(feature = "runtime_feagi_design_server")]

use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

use feagi_genome::genome_worker::genome_server::genome_load::GenomeGate;

type FIQ = FeagiIndexQuantizationLegacy;
type StorageGenome = GenomeStorageLiteOrFull<FIQ>;

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

/// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>, agent: Option<&str>) -> (u16, Value) {
    send(address, method, path, body.map(Value::to_string).unwrap_or_default().as_bytes(), agent)
}

fn send(address: SocketAddr, method: &str, path: &str, body: &[u8], agent: Option<&str>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let agent = agent.map(|agent| format!("X-FEAGI-Agent-Id: {agent}\r\n")).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{agent}\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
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

fn start_genome() -> StorageGenome {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    GenomeStorageLiteOrFull::Lite(GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite())
}

/// Its own gate for each server, kept for as long as the tests run
fn new_gate() -> &'static GenomeGate {
    &vec![GenomeGate::new()].leak()[0]
}

/// The server and its address
fn start_server(genome: StorageGenome) -> (DesignerBrainServerWorker, SocketAddr) {
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: genome,
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
        genome_gate: new_gate(),
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    // Until the first brain is in place
    let start = std::time::Instant::now();
    while call(address, "GET", "/v1/system/health_check", None, None).1["brain_regions_root"].is_null() {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "no brain");
    }
    (brain, address)
}

#[test]
fn a_morphology_edit_is_listed_with_its_shape() {
    let (_server, address) = start_server(start_genome());
    let made = json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 0, 0]]}});
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&made), Some("tool-1"));
    assert_eq!(status, 200, "{reply}");
    let (status, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(status, 200, "{page}");
    println!("{page}");
    assert_eq!(page["latest_sequence"], 1, "{page}");
    assert_eq!(page["changes"][0]["operation"]["kind"], "create_morphology", "{page}");
    assert_eq!(page["changes"][0]["agent_id"], "tool-1", "{page}");
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&made), Some(&"a".repeat(129)));
    assert_eq!(status, 400, "{reply}");
}

/// A server with one recorded change, and its start genome as a file
fn server_with_one_change() -> (DesignerBrainServerWorker, SocketAddr, Vec<u8>) {
    let genome = start_genome().to_file_bytes().unwrap();
    let (server, address) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    let shape = json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 0, 0]]}});
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&shape), None);
    assert_eq!(status, 200, "{reply}");
    (server, address, genome)
}

fn read_since(address: SocketAddr, since: u64) -> Value {
    call(address, "GET", &format!("/v1/genome/changes?since={since}"), None, None).1
}

#[test]
fn a_load_that_is_refused_leaves_the_record() {
    let (_server, address, _) = server_with_one_change();
    let before = read_since(address, 0);
    let (status, reply) = send(address, "POST", "/v1/genome/upload", b"not a genome", None);
    assert_eq!(status, 400, "{reply}");
    assert_eq!(read_since(address, 0), before);
    assert_eq!((before["latest_sequence"].as_u64(), &before["gap"]), (Some(1), &json!(false)), "{before}");
}

/// The essentials with one area of 200 million neurons, which the engine can't hold
fn essentials_with_200_million_neurons() -> StorageGenome {
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap());
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(
            GenomeObjectMetadata::new("Inner".to_string(), String::new()),
            Default::default(),
            root,
            BrainRegionIDBuilder::default(),
        )
        .unwrap();
    let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        FIQ,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
    >();
    generator.neuron_layout =
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            2000, 1000, 100, 1,
        ]));
    let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<
        NMNeurogenesisGeneratorTag<FIQ>,
    >(generator);
    let request = CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ());
    builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Too large".to_string(), String::new()),
            Default::default(),
            region,
            request,
        )
        .unwrap();
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

#[test]
fn a_load_that_fails_after_the_old_brain_stopped_leaves_no_record() {
    let (_server, address, genome) = server_with_one_change();
    let too_large = essentials_with_200_million_neurons().to_file_bytes().unwrap();
    let (status, reply) = send(address, "POST", "/v1/genome/upload", &too_large, None);
    assert_eq!(status, 400, "{reply}");
    // No brain is left, so there is no record to read
    let (status, reply) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!((status, reply["error"].as_str()), (409, Some("NoGenome")), "{reply}");

    let (status, reply) = send(address, "POST", "/v1/genome/upload", &genome, None);
    assert_eq!(status, 200, "{reply}");
    // Only that a genome was loaded is left, and a reader of the old record is told it missed some
    let page = read_since(address, 1);
    println!("{page}");
    let changes = page["changes"].as_array().expect("a page");
    let found = (changes.len(), &changes[0]["operation"]["kind"], &changes[0]["sequence"], &page["gap"]);
    assert_eq!(found, (1, &json!("genome_loaded"), &json!(3), &json!(true)), "{page}");
}

#[test]
fn a_load_leaves_only_that_a_genome_was_loaded() {
    let (_server, address, genome) = server_with_one_change();
    let (status, reply) = send(address, "POST", "/v1/genome/upload?file_name=next", &genome, None);
    assert_eq!(status, 200, "{reply}");
    // A reader that had all of the old brain sees the load
    let page = read_since(address, 1);
    let changes = page["changes"].as_array().expect("a page");
    assert_eq!((changes.len(), &page["gap"]), (1, &json!(false)), "{page}");
    let marker = (
        &changes[0]["operation"],
        &changes[0]["targets"],
        &changes[0]["sequence"],
        &changes[0]["replayable"],
    );
    let operation = json!({"kind": "genome_loaded", "genome_id": "", "genome_title": "next"});
    assert_eq!(
        marker,
        (&operation, &json!([{"kind": "genome", "id": ""}]), &json!(2), &json!(false)),
        "{page}"
    );
    // One that had less is told it missed some, and the old entry is gone
    let page = read_since(address, 0);
    assert_eq!(
        (page["changes"].as_array().map(Vec::len), &page["gap"]),
        (Some(1), &json!(true)),
        "{page}"
    );
}
