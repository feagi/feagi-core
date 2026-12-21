#![cfg(feature = "std")]

//! What the burst engine routes answer from the metrics the genome manager asked its connectome for: while
//! running, while paused, when the connectome is gone, and before the first full second

#[allow(dead_code)] // Only a part of it is used here
mod common;

use common::{stand_in_connectome_with, StandInControls, FIQ};
use core::time::Duration;
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_burst::burst_basis::metrics::{BurstEngineMetrics, BurstWindow};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{
    ReadBurstCounterFeagiRequestMessage, ReadFrequencyStatusFeagiRequestMessage, ReadFrequencyStatusFeagiRequestMessageResponse, ReadStatsFeagiRequestMessage, ReadStatsFeagiRequestMessageResponse,
    ReadStatusFeagiRequestMessage, ReadStatusFeagiRequestMessageResponse,
};
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use std::sync::atomic::Ordering;

/// How long a test waits for a condition before it gives up. Only reached if something is broken
const WAIT_LIMIT: Duration = Duration::from_secs(60);

type Requester = FeagiCategoryRequester<BurstEngineRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

fn void_genome(frequency_hz: f64) -> GenomeStorageLiteOrFull<FIQ> {
    let rate = TargetFrequency::new_from_frequency(frequency_hz).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_void(GenomeObjectMetadata::new("Void".to_string(), String::new()), rate, BrainRegionIDBuilder::default());
    GenomeStorageLiteOrFull::Lite(genome.export_as_storage_genome_lite())
}

fn approx(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-6, "{actual} is not {expected}");
}

fn read_counter(requester: &mut Requester) -> u64 {
    let request = BurstEngineRequests::ReadBurstCounter(ReadBurstCounterFeagiRequestMessage {});
    let BurstEngineResponses::ReadBurstCounter(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    response.burst_count
}

fn read_status(requester: &mut Requester) -> ReadStatusFeagiRequestMessageResponse {
    let request = BurstEngineRequests::ReadStatus(ReadStatusFeagiRequestMessage {});
    let BurstEngineResponses::ReadStatus(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    response
}

fn read_stats(requester: &mut Requester) -> ReadStatsFeagiRequestMessageResponse {
    let request = BurstEngineRequests::ReadStats(ReadStatsFeagiRequestMessage {});
    let BurstEngineResponses::ReadStats(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    response
}

fn read_frequency_status(requester: &mut Requester) -> ReadFrequencyStatusFeagiRequestMessageResponse {
    let request = BurstEngineRequests::ReadFrequencyStatus(ReadFrequencyStatusFeagiRequestMessage {});
    let BurstEngineResponses::ReadFrequencyStatus(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    response
}

fn read_config(requester: &mut Requester) -> ReadConfigFeagiRequestMessageResponse {
    let request = BurstEngineRequests::ReadConfig(ReadConfigFeagiRequestMessage {});
    let BurstEngineResponses::ReadConfig(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    response
}

/// The genome manager takes new numbers by itself, so a test reads until they show
fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !condition() {
        assert!(start.elapsed() < WAIT_LIMIT, "{what} never happened");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Runs `test` against a genome manager on a stand in connectome, then stops both
fn with_worker(genome: GenomeStorageLiteOrFull<FIQ>, controls: StandInControls, test: impl FnOnce(&mut Requester, &mut GenomeManagerRequesters)) {
    let (connectome_requester, connectome) = stand_in_connectome_with(controls);
    let builder = GenomeManagerWorkerBuilder::with_genome(genome);
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let mut burst_engine = requesters.burst_engine.clone();
    test(&mut burst_engine, &mut requesters);
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
    connectome.join().unwrap();
}

type GenomeManagerRequesters = feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>;

/// 10 bursts in all, 30 in the last second that took 60 ms. 2 were late, by 3 ms in all
fn running_metrics() -> BurstEngineMetrics {
    BurstEngineMetrics {
        bursts: 10,
        burst_time_longest: Duration::from_millis(5),
        late_bursts: 2,
        late_by_total: Duration::from_millis(3),
        late_by_longest: Duration::from_millis(2),
        visualizations_skipped: 4,
        learned_mappings_filled: 0,
        last_second: Some(BurstWindow { bursts: 30, burst_time: Duration::from_millis(60), running_time: Duration::from_secs(1) }),
        current_second: BurstWindow { bursts: 5, burst_time: Duration::from_millis(5), running_time: Duration::from_millis(200) },
    }
}

#[test]
fn routes_answer_what_the_engine_measured_while_running() {
    let controls = StandInControls::default();
    *controls.metrics.lock().unwrap() = running_metrics();
    with_worker(void_genome(30.0), controls, |requester, _| {
        wait_until("the first numbers", || read_counter(requester) == 10);

        let status = read_status(requester);
        assert!(status.active && !status.paused);
        assert_eq!(status.burst_count, 10);
        approx(status.frequency_hz, 30.0);

        let stats = read_stats(requester);
        assert!(stats.active && !stats.paused);
        assert_eq!(stats.burst_count, 10);
        approx(stats.frequency_hz, 30.0);
        approx(stats.burst_time_average_ms, 2.0);
        approx(stats.burst_time_longest_ms, 5.0);
        assert_eq!(stats.late_burst_count, 2);
        approx(stats.late_by_average_ms, 1.5);
        approx(stats.late_by_longest_ms, 2.0);
        assert_eq!(stats.skipped_visualization_count, 4);

        let frequency_status = read_frequency_status(requester);
        approx(frequency_status.target_frequency_hz, 30.0);
        approx(frequency_status.actual_frequency_hz, 30.0);
        assert_eq!(frequency_status.burst_count, 10);
        assert!(!frequency_status.is_measuring);

        let config = read_config(requester);
        assert!(config.is_running && !config.is_paused);
        approx(config.target_frequency_hz, 30.0);
    });
}

#[test]
fn until_a_full_second_has_run_the_numbers_come_from_the_second_in_progress() {
    let controls = StandInControls::default();
    // 4 bursts in 0.4 s
    *controls.metrics.lock().unwrap() = BurstEngineMetrics {
        bursts: 4,
        current_second: BurstWindow { bursts: 4, burst_time: Duration::from_millis(4), running_time: Duration::from_millis(400) },
        ..Default::default()
    };
    with_worker(void_genome(30.0), controls, |requester, _| {
        wait_until("the first numbers", || read_counter(requester) == 4);
        let frequency_status = read_frequency_status(requester);
        assert!(frequency_status.is_measuring);
        approx(frequency_status.actual_frequency_hz, 10.0);
        approx(read_stats(requester).burst_time_average_ms, 1.0);
    });
}

#[test]
fn a_paused_engine_is_active_and_paused_and_measures_no_rate() {
    let controls = StandInControls::default();
    *controls.metrics.lock().unwrap() = running_metrics();
    let refuse_property_edits = controls.refuse_property_edits.clone();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    with_worker(GenomeStorageLiteOrFull::Lite(genome), controls, |requester, requesters| {
        wait_until("the first numbers", || read_counter(requester) == 10);
        assert!(read_config(requester).is_running && !read_config(requester).is_paused);

        // An edit pauses the connectome. This one is answered so that the genome manager can't resume it
        refuse_property_edits.store(true, Ordering::SeqCst);
        let names = block_on_thread(requesters.cortical_area.make_request(CorticalAreaRequests::ReadCorticalIdNameMapping(ReadCorticalIdNameMappingFeagiRequestMessage {}))).unwrap();
        let CorticalAreaResponses::ReadCorticalIdNameMapping(Ok(names)) = names else { panic!("names could not be read") };
        let marco = names.mapping.iter().find(|(_, name)| *name == "Marco").unwrap().0.clone();
        let changes = serde_json::from_value(serde_json::json!({"neuron_fire_threshold": 2.5})).unwrap();
        let edit = CorticalAreaEdit { cortical_id: marco, changes, others: Default::default() };
        let edited = block_on_thread(requesters.cortical_area.make_request(CorticalAreaRequests::EditCorticalArea(EditCorticalAreaFeagiRequestMessage { edit }))).unwrap();
        assert!(matches!(edited, CorticalAreaResponses::EditCorticalArea(Err(_))));

        let status = read_status(requester);
        assert!(status.active && status.paused);
        assert_eq!(status.burst_count, 10);
        assert_eq!(read_frequency_status(requester).actual_frequency_hz, 0.0);
        let config = read_config(requester);
        assert!(config.is_running && config.is_paused);
        assert!(read_stats(requester).paused);
    });
}

#[test]
fn an_engine_that_stops_answering_is_not_active_and_keeps_its_last_numbers() {
    let controls = StandInControls::default();
    *controls.metrics.lock().unwrap() = running_metrics();
    let refuse_metrics = controls.refuse_metrics.clone();
    with_worker(void_genome(30.0), controls, |requester, _| {
        wait_until("the first numbers", || read_counter(requester) == 10);
        assert!(read_status(requester).active);
        refuse_metrics.store(true, Ordering::SeqCst);
        wait_until("the engine was found not to answer", || !read_status(requester).active);
        let status = read_status(requester);
        assert!(!status.active && !status.paused);
        assert_eq!(status.burst_count, 10);
        assert_eq!(read_frequency_status(requester).actual_frequency_hz, 0.0);
        let config = read_config(requester);
        assert!(!config.is_running && !config.is_paused);
        assert!(!read_stats(requester).active);
    });
}

#[test]
fn with_the_connectome_gone_the_routes_answer_zeros_and_not_active_at_once() {
    let (connectome_requester, connectome_responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
    drop(connectome_responder);
    let builder = GenomeManagerWorkerBuilder::with_genome(void_genome(30.0));
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let requester = &mut requesters.burst_engine;

    assert_eq!(read_counter(requester), 0);
    let status = read_status(requester);
    assert!(!status.active && !status.paused);
    assert!(!read_config(requester).is_running);
    assert_eq!(read_frequency_status(requester).actual_frequency_hz, 0.0);

    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
}
