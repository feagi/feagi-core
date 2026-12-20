#![cfg(feature = "std")]

//! A real burst worker behind a real genome manager. An engine that hangs or panics inside `run_burst` must not hold
//! up reads: they still answer, and the burst count stands still. Reads never pause the engine, and a genome load
//! starts the count over

mod common;

use common::{builder_with_stored_mapping, FIQ};
use core::time::Duration;
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::BurstEngineNeuronIo;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum};
use feagi_connectome::connectome_burst::burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use feagi_connectome::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use feagi_connectome::connectome_burst::worker_commands::{NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{
    ReadBurstCounterFeagiRequestMessage, ReadFrequencyStatusFeagiRequestMessage, ReadStatsFeagiRequestMessage, ReadStatusFeagiRequestMessage,
};
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// How long a test waits for a condition before it gives up. Only reached if something is broken
const WAIT_LIMIT: Duration = Duration::from_secs(60);

type Requester = FeagiCategoryRequester<BurstEngineRequestCategory, FeagiRequestResponseChannelsAllocBackend>;
type InnerEngine = CPURayonBurstEngine<FIQ, ()>;

/// What the engine does once told to
#[derive(Clone, Copy)]
enum Trouble {
    /// Waits inside `run_burst` until the test lets go
    Hang,
    Panic,
}

struct TroubledEngineInitParameters {
    /// Set by the test when the engine should get into trouble
    trouble_now: Arc<AtomicBool>,
    trouble: Trouble,
    /// Told when the engine is in trouble, before it hangs or panics
    in_trouble: Sender<()>,
    /// A hanging engine waits on this, and goes on when the test drops the sender
    release: Receiver<()>,
}

/// Passes everything to the engine it wraps, until told to hang or panic inside `run_burst`
struct TroubledEngine {
    inner: InnerEngine,
    parameters: TroubledEngineInitParameters,
}

impl BurstEngineNeuronIo<FIQ> for TroubledEngine {}

impl BurstEngine<FIQ, ()> for TroubledEngine {
    type InitParameters = TroubledEngineInitParameters;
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
        if self.parameters.trouble_now.load(Ordering::SeqCst) {
            let _ = self.parameters.in_trouble.send(());
            match self.parameters.trouble {
                // Ends with an error once the test drops its sender
                Trouble::Hang => {
                    let _ = self.parameters.release.recv();
                }
                Trouble::Panic => panic!("the test engine panics on purpose"),
            }
        }
        self.inner.run_burst(send_visualization).await;
    }
}

fn read_counter(requester: &mut Requester) -> u64 {
    let request = BurstEngineRequests::ReadBurstCounter(ReadBurstCounterFeagiRequestMessage {});
    let BurstEngineResponses::ReadBurstCounter(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    response.burst_count
}

/// Makes the four burst reads and the config read, on another thread, giving up if the genome manager holds any of them up. Returns the burst count
/// of each of the four, and whether the engine counts as alive
fn read_everything_within(limit: Duration, mut requester: Requester) -> ([u64; 4], bool) {
    let (done, answers) = channel();
    std::thread::spawn(move || {
        let counter = read_counter(&mut requester);
        let BurstEngineResponses::ReadStatus(Ok(status)) = block_on_thread(requester.make_request(BurstEngineRequests::ReadStatus(ReadStatusFeagiRequestMessage {}))).unwrap() else { panic!("not read") };
        let BurstEngineResponses::ReadStats(Ok(stats)) = block_on_thread(requester.make_request(BurstEngineRequests::ReadStats(ReadStatsFeagiRequestMessage {}))).unwrap() else { panic!("not read") };
        let BurstEngineResponses::ReadFrequencyStatus(Ok(frequency)) =
            block_on_thread(requester.make_request(BurstEngineRequests::ReadFrequencyStatus(ReadFrequencyStatusFeagiRequestMessage {}))).unwrap()
        else {
            panic!("not read")
        };
        let BurstEngineResponses::ReadConfig(Ok(config)) = block_on_thread(requester.make_request(BurstEngineRequests::ReadConfig(ReadConfigFeagiRequestMessage {}))).unwrap() else { panic!("not read") };
        let _ = done.send(([counter, status.burst_count, stats.burst_count, frequency.burst_count], status.active && stats.active && config.is_running));
    });
    answers.recv_timeout(limit).expect("a read was held up by the stalled burst engine")
}

fn void_genome(frequency: TargetFrequency) -> GenomeStorageLiteOrFull<FIQ> {
    let genome = GenomeBuilder::<FIQ>::init_void(GenomeObjectMetadata::new("Void".to_string(), String::new()), frequency, BrainRegionIDBuilder::default());
    GenomeStorageLiteOrFull::Lite(genome.export_as_storage_genome_lite())
}

/// Starts a burst worker with a troubled engine and a genome manager reading it, lets the engine run, then gets it into
/// `trouble` and checks that every read, and a read of another category, still answer, with a count that stands still
fn reads_answer_while_the_engine_is_in(trouble: Trouble) {
    let trouble_now = Arc::new(AtomicBool::new(false));
    let (in_trouble, trouble_started) = channel();
    let (release_sender, release) = channel::<()>();

    let frequency = TargetFrequency::new_from_frequency(100.0).unwrap();
    let neural_processor_builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), TroubledEngine> {
        initial_target_frequency: frequency,
        initial_visualization_frequency: frequency,
        engine_init_parameters: TroubledEngineInitParameters { trouble_now: trouble_now.clone(), trouble, in_trouble, release },
        neuron_io: None,
    };
    let (_visualization, (connectome_requester, connectome_responder)) = neural_processor_builder.spawn_related_channel_pairs();
    let (mut neural_processor, ()) = neural_processor_builder.build_worker(&FeagiStdThreadSpawner, ((), connectome_responder)).unwrap();

    let builder = GenomeManagerWorkerBuilder::with_genome(void_genome(frequency));
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut genome_manager, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let requester = &mut requesters.burst_engine;

    // The engine runs for a while first, and the count grows
    let start = std::time::Instant::now();
    while read_counter(requester) < 5 {
        assert!(start.elapsed() < WAIT_LIMIT, "the engine never ran bursts");
        std::thread::sleep(Duration::from_millis(1));
    }

    trouble_now.store(true, Ordering::SeqCst);
    trouble_started.recv_timeout(WAIT_LIMIT).expect("the engine never got into trouble");

    // Every reply the engine will ever send was sent before it told of the trouble, so the first read after it takes
    // them all. The count stands still from there
    let (first, _) = read_everything_within(WAIT_LIMIT, requester.clone());
    assert!(first[0] >= 5);
    assert!(first.iter().all(|count| *count == first[0]), "the routes disagree: {first:?}");
    std::thread::sleep(Duration::from_millis(200));
    let (later, alive) = read_everything_within(WAIT_LIMIT, requester.clone());
    assert_eq!(later, first, "the burst count moved with the engine stalled");
    // A region route still answers
    let titles = block_on_thread(requesters.region.make_request(RegionRequests::ReadRegionTitles(ReadRegionTitlesFeagiRequestMessage {}))).unwrap();
    assert!(matches!(titles, RegionResponses::ReadRegionTitles(Ok(_))));
    if matches!(trouble, Trouble::Hang) {
        // A hung engine looks alive for a while, with a count that stands still
        assert!(alive);
    }

    // Lets the hung engine go, so both workers can be joined. A panicked one is gone already, and
    // asking it to stop would wait for an answer that never comes
    drop(release_sender);
    block_on_thread(genome_manager.stop()).unwrap();
    genome_manager.join().unwrap();
    if matches!(trouble, Trouble::Hang) {
        block_on_thread(neural_processor.stop()).unwrap();
        neural_processor.join().unwrap();
    } else {
        assert!(neural_processor.join().is_err());
    }
}

#[test]
fn reads_answer_and_the_count_stands_still_while_the_engine_hangs() {
    reads_answer_while_the_engine_is_in(Trouble::Hang);
}

#[test]
fn reads_answer_and_the_count_stands_still_after_the_engine_panics() {
    reads_answer_while_the_engine_is_in(Trouble::Panic);
}

/// A worker of the real engine with nothing special, and a genome manager reading it
struct RealBrain {
    neural_processor: feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>,
    genome_manager: feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>,
    requesters: feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>,
}

impl RealBrain {
    fn stop(mut self) {
        block_on_thread(self.genome_manager.stop()).unwrap();
        self.genome_manager.join().unwrap();
        block_on_thread(self.neural_processor.stop()).unwrap();
        self.neural_processor.join().unwrap();
    }
}

type Engine = CPURayonBurstEngine<FIQ, ()>;

#[test]
fn a_burst_counter_read_100_times_never_pauses_the_loop() {
    let frequency = TargetFrequency::new_from_frequency(100.0).unwrap();
    let neural_processor_builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), Engine> {
        initial_target_frequency: frequency,
        initial_visualization_frequency: frequency,
        engine_init_parameters: CPURayonBurstEngineInitParameters::default(),
        neuron_io: None,
    };
    let (_visualization, (connectome_requester, connectome_responder)) = neural_processor_builder.spawn_related_channel_pairs();
    let (neural_processor, ()) = neural_processor_builder.build_worker(&FeagiStdThreadSpawner, ((), connectome_responder)).unwrap();
    let builder = GenomeManagerWorkerBuilder::with_genome(void_genome(frequency));
    let (requesters, responders) = builder.spawn_related_channel_pairs();
    let (genome_manager, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let mut brain = RealBrain { neural_processor, genome_manager, requesters };
    let requester = &mut brain.requesters.burst_engine;

    let start = std::time::Instant::now();
    while read_counter(requester) < 3 {
        assert!(start.elapsed() < WAIT_LIMIT, "the engine never ran bursts");
        std::thread::sleep(Duration::from_millis(1));
    }
    let before = read_counter(requester);
    for _ in 0..100 {
        read_counter(requester);
        let BurstEngineResponses::ReadConfig(Ok(config)) = block_on_thread(requester.make_request(BurstEngineRequests::ReadConfig(ReadConfigFeagiRequestMessage {}))).unwrap() else { panic!("not read") };
        assert!(config.is_running && !config.is_paused, "a read paused the engine");
    }
    // The engine goes on bursting after all of them
    let start = std::time::Instant::now();
    while read_counter(requester) <= before {
        assert!(start.elapsed() < WAIT_LIMIT, "the engine stopped bursting after the reads");
        std::thread::sleep(Duration::from_millis(1));
    }
    brain.stop();
}

#[test]
fn the_count_starts_over_when_a_genome_is_loaded() {
    let frequency = TargetFrequency::new_from_frequency(30.0).unwrap();
    let neural_processor_builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), Engine> {
        initial_target_frequency: frequency,
        initial_visualization_frequency: frequency,
        engine_init_parameters: CPURayonBurstEngineInitParameters::default(),
        neuron_io: None,
    };
    let (_visualization, (connectome_requester, connectome_responder)) = neural_processor_builder.spawn_related_channel_pairs();
    let (neural_processor, ()) = neural_processor_builder.build_worker(&FeagiStdThreadSpawner, ((), connectome_responder)).unwrap();

    // The empty engine bursts until a genome loads. Asked directly, as no genome manager is there yet
    let mut asker = connectome_requester.clone();
    let mut count_asked = move || {
        let query = NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditQueryMetrics.into());
        match block_on_thread(asker.make_request(query)).unwrap() {
            NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::QueryMetrics(metrics))) => metrics.0.bursts,
            _ => panic!("not metrics"),
        }
    };
    let start = std::time::Instant::now();
    while count_asked() < 30 {
        assert!(start.elapsed() < WAIT_LIMIT, "the empty engine never ran bursts");
        std::thread::sleep(Duration::from_millis(1));
    }
    let before_load = count_asked();

    let (genome_builder, _, _) = builder_with_stored_mapping();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome_builder.export_as_storage_genome_lite()));
    let (requesters, responders) = builder.spawn_related_channel_pairs();
    let (genome_manager, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let mut brain = RealBrain { neural_processor, genome_manager, requesters };

    // The first answer comes once the genome manager has loaded, and its count started over with the genome
    let after_load = read_counter(&mut brain.requesters.burst_engine);
    assert!(after_load < before_load, "the count was {before_load} before the genome loaded and {after_load} after");
    brain.stop();
}
