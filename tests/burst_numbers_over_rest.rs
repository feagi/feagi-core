//! The real REST server in front of a genome manager and a burst worker whose engine takes 2 seconds per burst, or hangs.
//! While the burst numbers are read in a row, a call to another request category must answer as fast as without them,
//! as the REST server handles one connection at a time and a read that waited for a burst would hold up every call
#![cfg(feature = "runtime_feagi_design_server")]

use core::time::Duration;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiRequestCategory};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::BurstEngineNeuronIo;
use feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use feagi_connectome::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use feagi_core::runtimes::brain_server::request_system::{ReadCorticalAreaVisualizationSkipRateFeagiRequestMessageResponse, SystemRequestCategory, SystemRequests, SystemResponses};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::requests::category_structs::{GenomeManagerConfigurables, GenomeManagerRequesters};
use feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use feagi_interop::transport::rest::server::server_std::StdRestServerBuilder;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

type FIQ = FeagiIndexQuantizationStandard;
type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;
type InnerEngine = CPURayonBurstEngine<FIQ, ()>;
type RestGroup = (GenomeManagerRequesters<ChannelBackend>, FeagiCategoryRequester<SystemRequestCategory, ChannelBackend>);

/// A call to the other category must answer within this, far below the 2 seconds of a burst. Generous, so a loaded
/// machine does not fail it
const CALL_LIMIT: Duration = Duration::from_secs(1);

/// How many calls to the other category are timed
const TIMED_CALLS: usize = 30;

/// How long a test waits for a condition before it gives up. Only reached if something is broken
const WAIT_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
enum Behavior {
    /// Every burst takes this long
    Slow(Duration),
    /// Bursts normally until the test sets `hang_now`, then the burst never ends, until the test lets go
    Hang,
}

struct SlowEngineInitParameters {
    behavior: Behavior,
    /// Set by the test when a hanging engine should hang
    hang_now: Arc<AtomicBool>,
    /// A hanging engine waits on this, and goes on when the test drops the sender
    release: Receiver<()>,
}

/// Passes everything to the engine it wraps, but takes its time to burst
struct SlowEngine {
    inner: InnerEngine,
    parameters: SlowEngineInitParameters,
}

impl BurstEngineNeuronIo<FIQ> for SlowEngine {}

impl BurstEngine<FIQ, ()> for SlowEngine {
    type InitParameters = SlowEngineInitParameters;
    type InitError = CPURayonBurstEngineInitError;
    type ConnectomeData = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeData;
    type ConnectomeAllocator = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeAllocator;

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualization_transmitter: ()) -> Result<Self, Self::InitError> {
        let inner = <InnerEngine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), engine_index, visualization_transmitter).await?;
        Ok(Self { inner, parameters })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        self.inner.get_connectome_allocator_and_connectome_data()
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        match self.parameters.behavior {
            Behavior::Slow(time) => std::thread::sleep(time),
            // Ends with an error once the test drops its sender
            Behavior::Hang => {
                if self.parameters.hang_now.load(Ordering::SeqCst) {
                    let _ = self.parameters.release.recv();
                }
            }
        }
        self.inner.run_burst(send_visualization).await;
    }
}

/// Sends one HTTP request and returns the status code and body of the response
fn http(address: SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("response has a status line");
    let body = response.split_once("\r\n\r\n").map(|(_, body)| body.trim().to_string()).unwrap_or_default();
    (status, body)
}

/// A port nothing listens on right now
fn free_address() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap()
}

/// Times `TIMED_CALLS` calls to the other category, in milliseconds
fn time_other_category(address: SocketAddr) -> Vec<f64> {
    (0..TIMED_CALLS)
        .map(|_| {
            let start = Instant::now();
            let (status, body) = http(address, "/v1/system/cortical_area_visualization_skip_rate");
            let elapsed = start.elapsed();
            assert_eq!(status, 200, "{body}");
            assert!(elapsed < CALL_LIMIT, "a call to the other category took {elapsed:?}");
            elapsed.as_secs_f64() * 1000.0
        })
        .collect()
}

fn summary(times: &[f64]) -> String {
    let longest = times.iter().cloned().fold(0.0, f64::max);
    let average = times.iter().sum::<f64>() / times.len() as f64;
    format!("{} calls, average {average:.2} ms, longest {longest:.2} ms", times.len())
}

fn burst_numbers_do_not_hold_up_other_calls(label: &str, behavior: Behavior) {
    let (release_sender, release) = channel::<()>();
    let hang_now = Arc::new(AtomicBool::new(false));
    let frequency = TargetFrequency::new_from_frequency(100.0).unwrap();
    let neural_processor_builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), SlowEngine> {
        initial_target_frequency: frequency,
        initial_visualization_frequency: frequency,
        engine_init_parameters: SlowEngineInitParameters { behavior, hang_now: hang_now.clone(), release },
        neuron_io: None,
    };
    let (_visualization, (connectome_requester, connectome_responder)) = neural_processor_builder.spawn_related_channel_pairs();
    let (mut neural_processor, ()) = neural_processor_builder.build_worker(&FeagiStdThreadSpawner, ((), connectome_responder)).unwrap();

    let genome = GenomeBuilder::<FIQ>::init_void(GenomeObjectMetadata::new("Void".to_string(), String::new()), frequency, BrainRegionIDBuilder::default());
    let genome_manager_builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome.export_as_storage_genome_lite()));
    let (genome_manager_requesters, genome_manager_responders) = genome_manager_builder.spawn_related_channel_pairs();
    let (mut genome_manager, ()) = genome_manager_builder.build_worker(&FeagiStdThreadSpawner, (genome_manager_responders, connectome_requester)).unwrap();

    // The other category is answered by a thread of its own, as the brain server worker does
    let (system_requester, system_responder) = SystemRequestCategory::spawn_alloc_requester_responser_pair(4);
    let stop_system = Arc::new(AtomicBool::new(false));
    let system_thread = {
        let stop_system = stop_system.clone();
        std::thread::spawn(move || {
            while !stop_system.load(Ordering::SeqCst) {
                let answered = block_on_thread(system_responder.try_process_next(async |request| match request {
                    SystemRequests::ReadCorticalAreaVisualizationSkipRate(_) => {
                        SystemResponses::ReadCorticalAreaVisualizationSkipRate(Ok(ReadCorticalAreaVisualizationSkipRateFeagiRequestMessageResponse { skip_rate: 1 }))
                    }
                    _ => SystemRequestCategory::not_implemented_response(&request),
                }));
                if answered.is_err() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        })
    };

    let address = free_address();
    let configurables = (GenomeManagerConfigurables::without_configurables(), SystemRequestCategory::EMPTY_CONFIGURABLES.expect("the system category declares no configurables"));
    let (mut rest_server, ()) = StdRestServerBuilder::<RestGroup>::new(address)
        .build_worker(&FeagiStdThreadSpawner, ((genome_manager_requesters, system_requester), configurables))
        .unwrap();

    // Waits for the first numbers. Before them a read waits up to a second
    let start = Instant::now();
    loop {
        let (status, body) = http(address, "/v1/burst_engine/status");
        if status == 200 && body.contains("\"active\":true") {
            break;
        }
        assert!(start.elapsed() < WAIT_LIMIT, "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }

    // From here on a hanging engine hangs in its next burst, and a slow one is slow as always
    hang_now.store(true, Ordering::SeqCst);
    let quiet = time_other_category(address);

    // Reads the numbers in a row on another thread, while the other category is timed
    let stop_reading = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicU64::new(0));
    let reader = {
        let (stop_reading, reads) = (stop_reading.clone(), reads.clone());
        std::thread::spawn(move || {
            let mut longest_read = Duration::ZERO;
            while !stop_reading.load(Ordering::SeqCst) {
                for path in ["/v1/burst_engine/burst_counter", "/v1/burst_engine/stats"] {
                    let start = Instant::now();
                    let (status, body) = http(address, path);
                    longest_read = longest_read.max(start.elapsed());
                    assert_eq!(status, 200, "{body}");
                    reads.fetch_add(1, Ordering::SeqCst);
                }
            }
            longest_read
        })
    };
    let busy = time_other_category(address);
    stop_reading.store(true, Ordering::SeqCst);
    let longest_read = reader.join().unwrap();

    println!("{label}: without reads: {}", summary(&quiet));
    println!("{label}: with {} reads of burst_counter and stats in a row, longest read {:.2} ms: {}", reads.load(Ordering::SeqCst), longest_read.as_secs_f64() * 1000.0, summary(&busy));
    assert!(reads.load(Ordering::SeqCst) >= 2, "no read was made");

    // The count stands still while the engine hangs, and the numbers are still served
    let (status, body) = http(address, "/v1/burst_engine/burst_counter");
    assert_eq!(status, 200, "{body}");

    // Stops in the order the brain server does. A hung engine is let go first
    stop_system.store(true, Ordering::SeqCst);
    system_thread.join().unwrap();
    drop(release_sender);
    block_on_thread(rest_server.stop()).unwrap();
    rest_server.join().unwrap();
    block_on_thread(genome_manager.stop()).unwrap();
    genome_manager.join().unwrap();
    block_on_thread(neural_processor.stop()).unwrap();
    neural_processor.join().unwrap();
}

#[test]
fn other_calls_are_not_held_up_while_burst_numbers_are_read_and_bursts_take_two_seconds() {
    burst_numbers_do_not_hold_up_other_calls("2 s bursts", Behavior::Slow(Duration::from_secs(2)));
}

#[test]
fn other_calls_are_not_held_up_while_burst_numbers_are_read_and_the_engine_hangs() {
    burst_numbers_do_not_hold_up_other_calls("hung engine", Behavior::Hang);
}
