//! Loading another genome into a running brain over HTTP. The tests of the reference genomes need a folder outside the
//! repository: `FEAGI_REFERENCE_SET` names it, with `genomes/`

use super::ports;

use crate::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use core::time::Duration;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_load::BuiltInGenomes;
use crate::feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use crate::feagi_migrator::migrate_genome;
use ports::free_address;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;
type Genome = GenomeStorageLiteOrFull<FIQ>;

const WAIT_LIMIT: Duration = Duration::from_secs(120);

/// Sends one request, and gives the status and the body of the reply
fn raw(address: SocketAddr, method: &str, path: &str, content_type: &str, body: &[u8]) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    stream.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    // A refused body may be closed before all of it is written
    let _ = stream.write_all(body);
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .unwrap_or_else(|error| panic!("no answer to {method} {path}: {error}"));
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("a reply has a status line");
    (status, text.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default())
}

fn call(address: SocketAddr, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let (status, text) = raw(address, method, path, "application/octet-stream", body);
    (status, serde_json::from_str(text.trim()).unwrap_or(Value::String(text)))
}

fn upload(address: SocketAddr, bytes: &[u8]) -> (u16, Value) {
    call(address, "POST", "/v1/genome/upload", bytes)
}

fn health(address: SocketAddr) -> Value {
    let (status, health) = call(address, "GET", "/v1/system/health_check", &[]);
    assert_eq!(status, 200, "{health}");
    health
}

fn burst_count(address: SocketAddr) -> u64 {
    let (status, reply) = call(address, "GET", "/v1/burst_engine/burst_counter", &[]);
    assert_eq!(status, 200, "{reply}");
    reply.as_u64().unwrap()
}

fn wait_until(address: SocketAddr, state: &str) -> Value {
    let start = Instant::now();
    loop {
        let health = health(address);
        if health["genome_state"] == json!(state) {
            return health;
        }
        assert!(start.elapsed() < WAIT_LIMIT, "never {state}: {health}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

struct Brain {
    worker: DesignerBrainServerWorker,
    address: SocketAddr,
}

impl Brain {
    fn start(genome: Genome, built_in_genomes: BuiltInGenomes) -> Self {
        let address = free_address();
        let mut zenoh = ZenohConfigurationBuilder::new();
        zenoh.set_ws_server_bind(free_address());
        let builder = DesignerBrainServerWorkerBuilder {
            advertised_addresses: Default::default(),
            rest_server_socket: address,
            rest_web_page_access: WebPageAccess::default(),
            auto_create_missing_cortical_areas: true,
            zenoh_configuration: zenoh.build().unwrap(),
            initial_genome: genome,
            run_seed: 0,
            data_folder: None,
            built_in_genomes,
        };
        let worker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
        Brain { worker, address }
    }

    fn started() -> Self {
        let brain = Self::start(essentials(), BuiltInGenomes::default());
        wait_until(brain.address, "loaded");
        brain
    }

    fn stop(mut self) {
        let start = Instant::now();
        block_on_thread(self.worker.stop()).expect("the brain server stops");
        self.worker.join().expect("the brain server did not panic");
        assert!(start.elapsed() < Duration::from_secs(10), "stopping took {:?}", start.elapsed());
    }
}

fn essentials() -> Genome {
    GenomeStorageLiteOrFull::Lite(
        GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap()).export_as_storage_genome_lite(),
    )
}

fn reference_genomes() -> Vec<(String, Vec<u8>)> {
    let set = PathBuf::from(std::env::var("FEAGI_REFERENCE_SET").expect("FEAGI_REFERENCE_SET must name the folder of the reference set"));
    let mut names: Vec<PathBuf> = std::fs::read_dir(set.join("genomes"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    names
        .iter()
        .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(path).unwrap()))
        .collect()
}

/// The count of areas, and that the brain bursts
fn areas_of_the_running_brain(address: SocketAddr) -> u64 {
    let before = burst_count(address);
    let start = Instant::now();
    while burst_count(address) == before {
        assert!(start.elapsed() < WAIT_LIMIT, "the brain does not burst");
        std::thread::sleep(Duration::from_millis(1));
    }
    health(address)["cortical_area_count"].as_u64().unwrap()
}

#[test]
fn a_genome_is_loaded_into_a_running_brain() {
    let brain = Brain::started();
    let address = brain.address;
    let first = health(address);
    assert_eq!(first["genome_num"], json!(1), "{first}");
    assert_eq!(first["engine_state"], json!("running"), "{first}");

    let file = essentials().to_file_bytes().unwrap();
    let (status, reply) = upload(address, &file);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["success"], json!(true), "{reply}");
    assert_eq!(reply["cortical_area_count"], first["cortical_area_count"], "{reply}");
    assert_eq!(reply["conversion"], Value::Null, "{reply}");

    let after = health(address);
    assert_eq!(after["genome_num"], json!(2), "{after}");
    assert_eq!(after["genome_state"], json!("loaded"), "{after}");
    assert_eq!(after["cortical_area_count"], first["cortical_area_count"], "{after}");
    areas_of_the_running_brain(address);
    brain.stop();
}

/// Each refused before the old brain stops, so it bursts on
#[test]
fn a_bad_file_changes_nothing() {
    let brain = Brain::started();
    let address = brain.address;
    let areas = areas_of_the_running_brain(address);
    let good = essentials().to_file_bytes().unwrap();
    let mut other_version = good.clone();
    other_version[8] = other_version[8].wrapping_add(1);
    let too_large = vec![b'F'; 1];
    let mut new_file_too_large = good.clone();
    new_file_too_large.resize(64 * 1024 * 1024 + 1, 0);
    // The kind is byte 11 of the header. A design under the kind of a connectome doesn't decode as one
    let mut connectome = good.clone();
    connectome[11] = 2;
    let cases: [(&str, &str, &[u8], u16, &str); 10] = [
        ("design marked as a connectome", "/v1/genome/upload", &connectome, 400, "FileDamaged"),
        ("text", "/v1/genome/upload", b"not a genome", 400, "NotAGenome"),
        ("empty JSON object", "/v1/genome/upload", b"{}", 400, "NotAGenome"),
        ("other JSON", "/v1/genome/upload", br#"{"name":"not a brain","values":[1,2]}"#, 400, "NotAGenome"),
        ("half a file", "/v1/genome/upload", &good[..good.len() / 2], 400, "FileDamaged"),
        ("other layout", "/v1/genome/upload", &other_version, 400, "UnsupportedVersion"),
        ("one byte", "/v1/genome/upload/file", &too_large, 400, "NotAGenome"),
        ("too large", "/v1/genome/upload", &new_file_too_large, 413, "FileTooLarge"),
        ("too large as a file", "/v1/genome/upload/file", &new_file_too_large, 413, "FileTooLarge"),
        ("no built in", "/v1/genome/upload/barebones", b"", 400, "BuiltInGenomeMissing"),
    ];
    for (name, path, body, expected, error) in cases {
        let before = burst_count(address);
        let (status, reply) = call(address, "POST", path, body);
        assert_eq!((status, reply["error"].as_str()), (expected, Some(error)), "{name}: {reply}");
        assert!(reply["message"].as_str().is_some_and(|message| !message.is_empty()), "{name}: {reply}");
        assert_eq!(areas_of_the_running_brain(address), areas, "{name}");
        assert!(burst_count(address) > before, "{name}: the brain was started again");
        assert_eq!(health(address)["genome_num"], json!(1), "{name}");
    }
    let (status, text) = raw(address, "POST", "/v1/genome/upload/file", "multipart/form-data; boundary=x", b"--x--");
    assert_eq!(status, 415, "{text}");
    assert_eq!(areas_of_the_running_brain(address), areas);
    brain.stop();
}

/// An upload whose sender goes away is not loaded, and gives its place back
#[test]
fn a_cut_off_upload_changes_nothing() {
    let brain = Brain::started();
    let address = brain.address;
    let file = essentials().to_file_bytes().unwrap();
    // More than the requests that may hold a connection
    for _ in 0..4 {
        let mut stream = TcpStream::connect(address).unwrap();
        write!(stream, "POST /v1/genome/upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", file.len()).unwrap();
        stream.write_all(&file[..file.len() / 2]).unwrap();
    }
    assert_eq!(health(address)["genome_num"], json!(1));
    let (status, reply) = upload(address, &file);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(health(address)["genome_num"], json!(2));
    brain.stop();
}

/// The built in genomes stand in for those the program that runs FEAGI would give
#[test]
fn the_built_in_genomes_load() {
    let file: &'static [u8] = essentials().to_file_bytes().unwrap().leak();
    let brain = Brain::start(
        essentials(),
        BuiltInGenomes {
            barebones: Some(file),
            essential: Some(file),
        },
    );
    wait_until(brain.address, "loaded");
    for name in ["barebones", "essential"] {
        let (status, reply) = call(brain.address, "POST", &format!("/v1/genome/upload/{name}"), &[]);
        assert_eq!(status, 200, "{reply}");
        assert_eq!(
            (reply["genome_id"].as_str(), reply["genome_title"].as_str()),
            (Some(name), Some(name)),
            "{reply}"
        );
        areas_of_the_running_brain(brain.address);
    }
    assert_eq!(health(brain.address)["genome_num"], json!(3));
    brain.stop();
}

/// 400 million neurons, which need about 12 GB
const TOO_LARGE: [usize; 4] = [2000, 2000, 100, 1];

fn genome_with_an_area_that_is_too_large() -> GenomeStorageLiteOrFull<FIQ> {
    genome_with_an_area(TOO_LARGE)
}

fn genome_with_an_area(size: [usize; 4]) -> GenomeStorageLiteOrFull<FIQ> {
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap());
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
    generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
        DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(size),
    );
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

/// FEAGI started with a genome the engine refuses has no brain, and takes the next upload
#[test]
fn an_upload_brings_a_brain_after_a_failed_start() {
    let brain = Brain::start(genome_with_an_area_that_is_too_large(), BuiltInGenomes::default());
    wait_until(brain.address, "error");
    let (status, reply) = call(brain.address, "GET", "/v1/cortical_area/cortical_area_id_list", &[]);
    assert_eq!((status, reply["error"].as_str()), (409, Some("NoGenome")), "{reply}");

    let (status, reply) = upload(brain.address, &essentials().to_file_bytes().unwrap());
    assert_eq!(status, 200, "{reply}");
    areas_of_the_running_brain(brain.address);
    assert_eq!(health(brain.address)["genome_state"], json!("loaded"));
    brain.stop();
}

/// A form with one part, as Studio (reqwest) and the Brain Visualizer write it
fn form(boundary: &str, field: &str, media_type: &str, file: &[u8]) -> Vec<u8> {
    let head =
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"brain.genome\"\r\nContent-Type: {media_type}\r\n\r\n");
    [head.as_bytes(), file, format!("\r\n--{boundary}--\r\n").as_bytes()].concat()
}

#[test]
fn a_form_of_studio_or_the_visualizer_is_loaded() {
    let brain = Brain::started();
    let address = brain.address;
    let file = essentials().to_file_bytes().unwrap();
    let senders = [
        (
            "Studio",
            "3f9a1c0de5b74e21-8a44c0b1f2d35e67-0c1d2e3f40516273-8495a6b7c8d9eafb",
            "application/vnd.feagi.genome+json",
        ),
        (
            "Visualizer at start",
            "----FeagiGenomeBoundary1766440000.123",
            "application/vnd.feagi.genome+json",
        ),
        (
            "Visualizer request",
            "----FeagiBoundary1766440000.1232851379",
            "application/vnd.feagi.genome+json",
        ),
    ];
    let send = |boundary: &str, body: &[u8]| {
        let (status, text) = raw(
            address,
            "POST",
            "/v1/genome/upload/file",
            &format!("multipart/form-data; boundary={boundary}"),
            body,
        );
        (status, serde_json::from_str::<Value>(text.trim()).unwrap_or(Value::String(text)))
    };
    for (number, (sender, boundary, media_type)) in senders.into_iter().enumerate() {
        let (status, reply) = send(boundary, &form(boundary, "file", media_type, &file));
        assert_eq!(status, 200, "{sender}: {reply}");
        assert_eq!(health(address)["genome_num"], json!(number + 2), "{sender}");
    }
    let good = form("b", "file", "application/octet-stream", &file);
    let cases = [
        ("cut off", good[..good.len() - 8].to_vec(), 400, "FormBroken"),
        ("not a form", b"abc".to_vec(), 400, "FormBroken"),
        (
            "another field",
            form("b", "genome", "application/octet-stream", &file),
            415,
            "FormNotSupported",
        ),
        ("no part", b"--b--\r\n".to_vec(), 415, "FormNotSupported"),
    ];
    for (name, body, expected, error) in cases {
        let (status, reply) = send("b", &body);
        assert_eq!((status, reply["error"].as_str()), (expected, Some(error)), "{name}: {reply}");
    }
    // Only where the old FEAGI takes a form
    let (status, text) = raw(address, "POST", "/v1/genome/upload", "multipart/form-data; boundary=b", &good);
    assert_eq!(status, 415, "{text}");
    assert_eq!(health(address)["genome_num"], json!(4));
    brain.stop();
}

/// The form around a file doesn't count towards the limit of the file
#[test]
fn a_form_is_refused_for_the_length_of_its_file_only() {
    const MOST: usize = 64 * 1024 * 1024;
    let brain = Brain::started();
    let address = brain.address;
    let areas = areas_of_the_running_brain(address);
    for path in ["/v1/genome/upload/file", "/v1/genome/amalgamation_by_upload"] {
        let send = |length: usize| {
            let mut file = essentials().to_file_bytes().unwrap();
            file.resize(length, 0);
            let body = form("b", "file", "application/octet-stream", &file);
            let (status, text) = raw(address, "POST", path, "multipart/form-data; boundary=b", &body);
            (status, serde_json::from_str::<Value>(text.trim()).unwrap_or(Value::String(text)))
        };
        // Read, and refused for what it holds
        let (status, reply) = send(MOST);
        assert_eq!((status, reply["error"].as_str()), (400, Some("FileDamaged")), "{path}: {reply}");
        // The second one is refused by the length of the body
        for length in [MOST + 1, MOST + 8 * 1024] {
            let before = burst_count(address);
            let (status, reply) = send(length);
            assert_eq!((status, reply["error"].as_str()), (413, Some("FileTooLarge")), "{path} {length}: {reply}");
            assert!(burst_count(address) > before, "{path}: the brain was started again");
        }
        assert_eq!(areas_of_the_running_brain(address), areas, "{path}");
        assert_eq!(health(address)["genome_num"], json!(1), "{path}");
    }
    brain.stop();
}

/// A stop waits for the running load, and returns. `Brain::stop` holds the time limit
#[test]
fn stopping_during_an_upload_returns() {
    let file = essentials().to_file_bytes().unwrap();
    for delay in [0, 1, 5, 20] {
        let brain = Brain::started();
        let address = brain.address;
        let file = file.clone();
        let request = std::thread::spawn(move || {
            let Ok(mut stream) = TcpStream::connect(address) else { return };
            let _ = write!(stream, "POST /v1/genome/upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", file.len());
            let _ = stream.write_all(&file);
            let _ = stream.read_to_end(&mut Vec::new());
        });
        std::thread::sleep(Duration::from_millis(delay));
        brain.stop();
        let _ = request.join();
    }
}

/// While uploads run and wait, health answers, an edit is refused, and more uploads than one running and one waiting are
/// refused at once. Stopping ends a load
#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn requests_during_a_load() {
    let genomes = reference_genomes();
    let large = genomes.iter().max_by_key(|(_, bytes)| bytes.len()).unwrap().1.clone();
    let brain = Brain::started();
    let address = brain.address;
    let (mut refused_edits, mut busy, mut loaded) = (0, 0, 0);
    for _ in 0..5 {
        std::thread::scope(|scope| {
            let uploads: Vec<_> = (0..8).map(|_| scope.spawn(|| upload(address, &large))).collect();
            while uploads.iter().any(|upload| !upload.is_finished()) {
                let start = Instant::now();
                let state = health(address)["genome_state"].clone();
                assert!(start.elapsed() < Duration::from_secs(1), "health waited {:?}", start.elapsed());
                if state == json!("loading") {
                    let (status, reply) = call(address, "POST", "/v1/agent/manual_stimulation", br#"{"stimulation_payload":{}}"#);
                    if reply["error"] == json!("GenomeLoading") {
                        assert_eq!(status, 409);
                        refused_edits += 1;
                    }
                }
            }
            for upload in uploads {
                let (status, reply) = upload.join().unwrap();
                if reply["error"] == json!("FilesBusy") {
                    assert_eq!(status, 503);
                    busy += 1;
                } else {
                    assert_eq!(status, 200, "{reply}");
                    loaded += 1;
                }
            }
        });
        wait_until(address, "loaded");
    }
    assert!(refused_edits > 0 && busy > 0 && loaded > 0, "nothing was seen during a load: {refused_edits} {busy} {loaded}");
    println!("loads: {loaded} done, {busy} refused as busy, {refused_edits} edits refused");
    // A stop while one loads
    let request = std::thread::spawn(move || {
        let Ok(mut stream) = TcpStream::connect(address) else { return };
        let _ = write!(
            stream,
            "POST /v1/genome/upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            large.len()
        );
        let _ = stream.write_all(&large);
        let _ = stream.read_to_end(&mut Vec::new());
    });
    std::thread::sleep(Duration::from_millis(20));
    brain.stop();
    let _ = request.join();
}

/// Every reference genome over REST, as it is and as a new file, with the time without a brain
#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn every_reference_genome_loads() {
    let brain = Brain::started();
    let address = brain.address;
    let mut loaded = 0;
    for (name, old) in reference_genomes() {
        let new: Genome = migrate_genome(&old).unwrap_or_else(|error| panic!("{name}: {error}")).genome;
        let new = new.to_file_bytes().unwrap();
        for (kind, bytes) in [("old", &old), ("new", &new)] {
            let done = AtomicBool::new(false);
            let (longest_health, without_brain, taken, reply) = std::thread::scope(|scope| {
                let loading = scope.spawn(|| {
                    let start = Instant::now();
                    let reply = upload(address, bytes);
                    done.store(true, Ordering::SeqCst);
                    (start.elapsed(), reply)
                });
                let (mut longest, mut from, mut until) = (Duration::ZERO, None, None);
                while !done.load(Ordering::SeqCst) {
                    let asked = Instant::now();
                    let health = health(address);
                    longest = longest.max(asked.elapsed());
                    if health["brain_readiness"] == json!(false) {
                        from.get_or_insert(asked);
                        until = Some(Instant::now());
                    }
                }
                let (taken, reply) = loading.join().unwrap();
                (longest, from.zip(until).map(|(from, until)| until - from), taken, reply)
            });
            let (status, reply) = reply;
            assert_eq!(status, 200, "{name} {kind}: {reply}");
            let areas = areas_of_the_running_brain(address);
            assert_eq!(reply["cortical_area_count"].as_u64(), Some(areas), "{name} {kind}");
            println!(
                "{name} {kind}: {} bytes, upload {taken:?}, without a brain {without_brain:?}, slowest health {longest_health:?}",
                bytes.len()
            );
            loaded += 1;
        }
    }
    println!("{loaded} loads");
    brain.stop();
}

/// The areas as listed, without their place in the engine, and the neurons and synapses the engine counts
fn what_runs(address: SocketAddr) -> (Value, u64, u64, u64) {
    let (status, mut areas) = call(address, "GET", "/v1/cortical_area/cortical_area/geometry", &[]);
    assert_eq!(status, 200, "{areas}");
    for area in areas.as_object_mut().into_iter().flat_map(|areas| areas.values_mut()) {
        area.as_object_mut().and_then(|area| area.remove("cortical_idx"));
    }
    areas_of_the_running_brain(address);
    let start = Instant::now();
    let mut before = None;
    loop {
        let health = health(address);
        let counts = (
            health["cortical_area_count"].as_u64(),
            health["neuron_count"].as_u64(),
            health["synapse_count"].as_u64(),
        );
        // The engine tells its counts a moment after a load
        if let (Some(count), Some(neurons), Some(synapses)) = counts {
            if neurons > 0 && before == Some(counts) {
                return (areas, count, neurons, synapses);
            }
        }
        before = Some(counts);
        assert!(start.elapsed() < WAIT_LIMIT, "no counts: {health}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Every genome in a list, one path per line, is uploaded into one server. One that loads gives what a server started with it
/// runs, as with `--genome`. Every other is refused with a name, and the brain before it goes on
#[test]
#[ignore = "needs a list of local genomes: set FEAGI_GENOME_LIST to it"]
fn every_listed_genome_loads_or_is_refused_by_name() {
    let list = std::fs::read_to_string(std::env::var("FEAGI_GENOME_LIST").expect("FEAGI_GENOME_LIST must name the list")).unwrap();
    let brain = Brain::started();
    let address = brain.address;
    let (mut loaded, mut differ) = (0, Vec::new());
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    for path in list.lines() {
        let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let before = health(address)["genome_num"].clone();
        let (status, reply) = upload(address, &bytes);
        if status == 200 {
            loaded += 1;
            let genome = migrate_genome(&bytes).unwrap_or_else(|error| panic!("{path}: {error}")).genome;
            let fresh = Brain::start(genome, BuiltInGenomes::default());
            wait_until(fresh.address, "loaded");
            if what_runs(address) != what_runs(fresh.address) {
                differ.push(path.to_string());
            }
            fresh.stop();
        } else {
            let name = reply["error"]
                .as_str()
                .unwrap_or_else(|| panic!("{path}: refused without a name: {status} {reply}"));
            *refused.entry(name.to_string()).or_default() += 1;
            // A build that fails leaves no brain, which the design allows only after the checks
            if name == "BuildFailed" || name == "BrainTooLarge" {
                println!("{name}: {path}: {reply}");
                assert_eq!(upload(address, &essentials().to_file_bytes().unwrap()).0, 200);
            } else {
                assert_eq!(health(address)["genome_num"], before, "{path}: {reply}");
                areas_of_the_running_brain(address);
            }
        }
    }
    println!("loaded {loaded}, refused {refused:?}, different {}: {differ:?}", differ.len());
    brain.stop();
    assert!(differ.is_empty());
}

fn reset(address: SocketAddr) -> (u16, Value) {
    call(address, "POST", "/v1/genome/reset", b"{}")
}

/// Asserts the answer to a reset that was carried out, and that there is no brain after it
fn reset_to_no_brain(address: SocketAddr) {
    let (status, reply) = reset(address);
    let message = "The brain was reset. There is no brain now. Load a brain";
    assert_eq!((status, reply), (200, json!({ "message": message })));
    // Already so when the reply arrives
    let health = health(address);
    assert_eq!(
        (&health["genome_state"], &health["brain_readiness"]),
        (&json!("missing"), &json!(false)),
        "{health}"
    );
    assert_eq!(health["cortical_area_count"], Value::Null, "{health}");
    for path in ["/v1/cortical_area/cortical_area_id_list", "/v1/genome/download"] {
        let (status, reply) = call(address, "GET", path, &[]);
        assert_eq!((status, reply["error"].as_str()), (409, Some("NoGenome")), "{path}: {reply}");
    }
    // The edits of the old interface are answered in another place than the genome's own calls
    for (path, body) in [
        ("/v1/cortical_area/cortical_area", json!({"cortical_id": "X19fcG93ZXI=", "leak": 0.5})),
        ("/v1/cortical_area/multi/cortical_area", json!({"cortical_id_list": ["X19fcG93ZXI="], "leak": 0.5})),
    ] {
        let (status, reply) = call(address, "PUT", path, body.to_string().as_bytes());
        assert_eq!((status, reply["error"].as_str()), (409, Some("NoGenome")), "{path}: {reply}");
    }
}

#[test]
fn a_reset_leaves_no_brain_and_an_upload_brings_one() {
    let brain = Brain::started();
    let address = brain.address;
    let areas = areas_of_the_running_brain(address);
    reset_to_no_brain(address);
    // Again, now without a brain
    reset_to_no_brain(address);
    // A bad file leaves it that way
    let (status, reply) = upload(address, b"not a genome");
    assert_eq!(status, 400, "{reply}");
    assert_eq!(health(address)["genome_state"], json!("missing"));

    let (status, reply) = upload(address, &essentials().to_file_bytes().unwrap());
    assert_eq!(status, 200, "{reply}");
    assert_eq!(areas_of_the_running_brain(address), areas);
    let health = health(address);
    assert_eq!(
        (&health["genome_state"], &health["genome_num"]),
        (&json!("loaded"), &json!(2)),
        "{health}"
    );
    brain.stop();
}

#[test]
fn a_reset_after_a_failed_start_clears_the_error() {
    let brain = Brain::start(genome_with_an_area_that_is_too_large(), BuiltInGenomes::default());
    wait_until(brain.address, "error");
    reset_to_no_brain(brain.address);
    brain.stop();
}

#[test]
fn a_reset_during_an_upload_is_refused() {
    let brain = Brain::started();
    let address = brain.address;
    // Takes long enough to be met while it loads
    let large = genome_with_an_area([200, 200, 100, 1]).to_file_bytes().unwrap();
    let done = AtomicBool::new(false);
    let mut refused = 0;
    std::thread::scope(|scope| {
        let loading = scope.spawn(|| {
            let reply = upload(address, &large);
            done.store(true, Ordering::SeqCst);
            reply
        });
        while !done.load(Ordering::SeqCst) && refused == 0 {
            if health(address)["genome_state"] == json!("loading") {
                let (status, reply) = reset(address);
                assert_eq!((status, reply["error"].as_str()), (409, Some("GenomeLoading")), "{reply}");
                refused += 1;
            }
        }
        let (status, reply) = loading.join().unwrap();
        assert_eq!(status, 200, "{reply}");
    });
    assert_eq!(refused, 1, "the upload was over before a reset met it");
    areas_of_the_running_brain(address);
    brain.stop();
}

fn file_name(address: SocketAddr) -> Value {
    call(address, "GET", "/v1/genome/file_name", &[]).1["genome_file_name"].clone()
}

/// A brain that was loaded from a file of this name
fn started_from_a_named_file() -> Brain {
    let brain = Brain::started();
    let bytes = essentials().to_file_bytes().unwrap();
    let (status, reply) = call(brain.address, "POST", "/v1/genome/upload?file_name=mine.genome", &bytes);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(file_name(brain.address), json!("mine.genome"));
    brain
}

#[test]
fn the_file_name_is_empty_after_a_reset() {
    let brain = started_from_a_named_file();
    reset_to_no_brain(brain.address);
    assert_eq!(file_name(brain.address), json!(""));
    brain.stop();
}

#[test]
fn the_file_name_is_empty_after_a_failed_load() {
    let brain = started_from_a_named_file();
    let bytes = genome_with_an_area_that_is_too_large().to_file_bytes().unwrap();
    let (status, reply) = upload(brain.address, &bytes);
    assert_eq!(status, 400, "{reply}");
    assert_eq!(health(brain.address)["genome_state"], json!("error"));
    assert_eq!(file_name(brain.address), json!(""));
    brain.stop();
}

/// The only case in which a load takes the brain of the user: the build fails after the old one is gone
#[test]
fn a_build_that_fails_over_a_running_brain_leaves_none_until_the_next_upload() {
    let brain = Brain::started();
    let address = brain.address;
    let areas = areas_of_the_running_brain(address);

    let (status, reply) = upload(address, &genome_with_an_area_that_is_too_large().to_file_bytes().unwrap());
    assert_eq!((status, reply["error"].as_str()), (400, Some("BrainTooLarge")), "{reply}");
    assert_eq!(health(address)["genome_state"], json!("error"));
    let (status, reply) = call(address, "GET", "/v1/cortical_area/cortical_area_id_list", &[]);
    assert_eq!((status, reply["error"].as_str()), (409, Some("NoGenome")), "{reply}");

    let (status, reply) = upload(address, &essentials().to_file_bytes().unwrap());
    assert_eq!(status, 200, "{reply}");
    assert_eq!(areas_of_the_running_brain(address), areas);
    brain.stop();
}

/// An area the engine can't run is told before the running brain is touched
#[test]
fn an_upload_with_an_area_the_engine_cant_run_keeps_the_running_brain() {
    let brain = Brain::started();
    let address = brain.address;
    let areas = areas_of_the_running_brain(address);
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap());
    let root = *builder.get_root_region_id();
    let inner = GenomeObjectMetadata::new("Inner".to_string(), String::new());
    let region = builder.add_brain_region(inner, Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let request = CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiSimpleQuantStandard32Bit>(());
    builder
        .add_cortical_area_with_spawning_request(GenomeObjectMetadata::new("Simple".to_string(), String::new()), Default::default(), region, request)
        .unwrap();
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());

    let (status, reply) = upload(address, &genome.to_file_bytes().unwrap());
    assert_eq!((status, reply["error"].as_str()), (501, Some("NotImplemented")), "{reply}");
    assert_eq!(health(address)["genome_state"], json!("loaded"));
    assert_eq!(areas_of_the_running_brain(address), areas);
    brain.stop();
}

/// The ID of a custom area as the old core wrote it: `c`, the number and 1 to 6, in base 64
fn old_custom_id(number: usize) -> String {
    let letter = b"AEIMQUYcgk"[number] as char;
    format!("Yw{letter}BAgMEBQY=")
}

/// An area of one neuron in an old genome
fn old_area(name: &str) -> Value {
    json!({
        "cortical_name": name, "block_boundaries": [1, 1, 1], "per_voxel_neuron_cnt": 1, "relative_coordinate": [1, 2, 3],
        "2d_coordinate": [4, 5], "refractory_period": 2, "firing_threshold": 1.5, "firing_threshold_limit": 0.0,
        "firing_threshold_increment_x": 0.0, "firing_threshold_increment_y": 0.0, "firing_threshold_increment_z": 0.0,
        "leak_coefficient": 0.25, "leak_variability": 0.0, "neuron_excitability": 1.0, "postsynaptic_current": 3.0,
        "postsynaptic_current_max": 30.0, "degeneration": 0.0, "psp_uniform_distribution": false, "mp_charge_accumulation": true,
        "mp_driven_psp": false, "consecutive_fire_cnt_max": 0, "snooze_length": 0, "cortical_mapping_dst": {}
    })
}

/// The converter and the old edits each have their own copy of the old words and defaults
#[test]
fn an_old_leak_block_gives_the_same_leak_in_a_genome_and_in_an_edit() {
    let blocks = [
        json!({"enabled": true}),
        json!({"enabled": true, "gain": 0.3, "leak_min": 0.1, "leak_max": 0.4, "arm_tau_bursts": null}),
        json!({"enabled": true, "leak_target": "current", "leak_current_min": 1.0, "leak_current_max": 3.0}),
        // This rule has no default for the last two
        json!({"enabled": true, "update_rule": "counter", "target_mode": "per_neuron", "leak_levels": 3, "counter_timeout_bursts": 5}),
        json!({
            "enabled": true, "update_rule": "counter", "leak_target": "current", "target_mode": "per_neuron",
            "silent_neurons": "unregulated", "target_firing_per_burst": 0.25, "rate_ema_tau_bursts": 40.0, "gain": 0.5,
            "leak_current_min": 1.5, "leak_current_max": 2.5, "update_every_n_bursts": 3, "arm_bursts": 70, "arm_tau_bursts": 9.0,
            "min_target_firing_per_burst": 0.125, "leak_levels": 4, "counter_timeout_bursts": 6
        }),
    ];
    let mut blueprint = json!({});
    for (at, block) in blocks.iter().enumerate() {
        blueprint[old_custom_id(2 * at)] = old_area(&format!("Converted {at}"));
        blueprint[old_custom_id(2 * at)]["rate_modulated_leak"] = block.clone();
        blueprint[old_custom_id(2 * at + 1)] = old_area(&format!("Edited {at}"));
    }
    let old_genome = json!({
        "genome_id": "leaks", "genome_title": "Leaks", "genome_schema_version": 7, "blueprint": blueprint, "brain_regions": {},
        "neuron_morphologies": {}, "physiology": {"simulation_timestep": 0.05, "max_age": 5}
    });
    let genome = migrate_genome(old_genome.to_string().as_bytes()).expect("the old genome converts").genome;
    let brain = Brain::start(genome, BuiltInGenomes::default());
    let address = brain.address;
    wait_until(address, "loaded");

    let (status, areas) = call(address, "GET", "/v1/connectome/cortical_areas/list/detailed", &[]);
    assert_eq!(status, 200, "{areas}");
    let id_of = |name: String| {
        let named = areas.as_object().unwrap().iter().find(|(_, area)| area["cortical_name"] == json!(name));
        named.unwrap_or_else(|| panic!("no area {name}: {areas}")).0.clone()
    };
    for (at, block) in blocks.iter().enumerate() {
        let (converted, edited) = (id_of(format!("Converted {at}")), id_of(format!("Edited {at}")));
        let edit = json!({"cortical_id": edited, "rate_modulated_leak": block});
        let (status, reply) = call(address, "PUT", "/v1/cortical_area/cortical_area", edit.to_string().as_bytes());
        assert_eq!(status, 200, "{block}: {reply}");
        let leak_of = |id: &str| {
            let asked = json!({"cortical_id": id}).to_string();
            let (status, area) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", asked.as_bytes());
            assert_eq!(status, 200, "{area}");
            area["neuron_leak_homeostat"].clone()
        };
        let leak = leak_of(&converted);
        assert!(leak.is_object(), "{block}: {leak}");
        assert_eq!(leak, leak_of(&edited), "{block}");
    }
    brain.stop();
}
