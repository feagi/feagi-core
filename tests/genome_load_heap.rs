//! The heap over a thousand genome loads. A program of its own, as it counts every byte of the process.
//! `FEAGI_REFERENCE_SET` names a folder outside the repository, with `genomes/`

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
use feagi_core::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_core::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use ports::free_address;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;

const WAIT_LIMIT: Duration = Duration::from_secs(120);

/// Counts the bytes the process holds on the heap. Resident memory also counts freed blocks the system's allocator keeps
struct Counting;
static HELD: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Sends one request, and gives the status and the body of the reply
fn call(address: SocketAddr, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    stream.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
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
    let body = text.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default();
    (status, serde_json::from_str(body.trim()).unwrap_or(Value::String(body)))
}

fn upload(address: SocketAddr, bytes: &[u8]) -> (u16, Value) {
    call(address, "POST", "/v1/genome/upload", bytes)
}

fn health(address: SocketAddr) -> Value {
    let (status, health) = call(address, "GET", "/v1/system/health_check", &[]);
    assert_eq!(status, 200, "{health}");
    health
}

struct Brain {
    worker: DesignerBrainServerWorker,
    address: SocketAddr,
}

impl Brain {
    fn started() -> Self {
        let address = free_address();
        let mut zenoh = ZenohConfigurationBuilder::new();
        zenoh.set_ws_server_bind(free_address());
        let essentials = GenomeStorageLiteOrFull::Lite(
            GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap()).export_as_storage_genome_lite(),
        );
        let builder = DesignerBrainServerWorkerBuilder {
            advertised_addresses: Default::default(),
            rest_server_socket: address,
            rest_web_page_access: WebPageAccess::default(),
            auto_create_missing_cortical_areas: true,
            zenoh_configuration: zenoh.build().unwrap(),
            initial_genome: essentials,
            run_seed: 0,
            data_folder: None,
            built_in_genomes: Default::default(),
        };
        let worker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
        let start = Instant::now();
        loop {
            let health = health(address);
            if health["genome_state"] == json!("loaded") {
                break;
            }
            assert!(start.elapsed() < WAIT_LIMIT, "never loaded: {health}");
            std::thread::sleep(Duration::from_millis(2));
        }
        Brain { worker, address }
    }

    fn stop(mut self) {
        let start = Instant::now();
        block_on_thread(self.worker.stop()).expect("the brain server stops");
        self.worker.join().expect("the brain server did not panic");
        assert!(start.elapsed() < Duration::from_secs(10), "stopping took {:?}", start.elapsed());
    }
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

#[test]
#[ignore = "takes long, and measures the heap of the whole process: run it alone"]
fn a_thousand_loads_in_a_row() {
    let genomes = reference_genomes();
    let files: Vec<&Vec<u8>> = genomes
        .iter()
        .filter(|(name, _)| name.starts_with("shipped_core"))
        .map(|(_, bytes)| bytes)
        .collect();
    assert_eq!(files.len(), 2);
    let brain = Brain::started();
    let mut first_ten = 0;
    for number in 0..1000 {
        let (status, reply) = upload(brain.address, files[number % 2]);
        assert_eq!(status, 200, "load {number}: {reply}");
        if number < 10 {
            first_ten = first_ten.max(HELD.load(Ordering::Relaxed));
        }
    }
    let end = HELD.load(Ordering::Relaxed);
    println!("1000 loads answered. Heap: {first_ten} bytes at most in the first ten, {end} at the end");
    assert!(end <= first_ten + first_ten / 10, "{end} bytes against {first_ten}");
    assert_eq!(health(brain.address)["genome_num"], json!(1001));
    brain.stop();
}
