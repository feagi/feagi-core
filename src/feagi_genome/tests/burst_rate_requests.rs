#![cfg(feature = "std")]

use super::common;

use common::{stand_in_connectome, stand_in_connectome_with, ConnectomeAsked, StandInControls, FIQ};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::ConnectomeRequester;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;

/// Of the essentials genome a worker starts with by default, in hz
const GENOME_RATE: f64 = 30.0;

type Requester = FeagiCategoryRequester<BurstEngineRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

/// Starts a worker with the given builder on the given connectome, runs `requests`, then stops it
fn with_worker_on(builder: GenomeManagerWorkerBuilder<FIQ>, connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>, requests: impl FnOnce(&mut Requester)) {
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome)).unwrap();
    requests(&mut requesters.burst_engine);
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
}

/// Every burst rate the connectome was set to by loading the genome and running `requests`
fn burst_rates_set_by(requests: impl FnOnce(&mut Requester)) -> Vec<TargetFrequency> {
    let (requester, connectome) = stand_in_connectome();
    with_worker_on(Default::default(), requester, requests);
    connectome
        .join()
        .unwrap()
        .into_iter()
        .filter_map(|asked| match asked {
            ConnectomeAsked::BurstRate(rate) => Some(rate),
            _ => None,
        })
        .collect()
}

fn hz(frequency: f64) -> TargetFrequency {
    TargetFrequency::new_from_frequency(frequency).unwrap()
}

fn set_timestep(requester: &mut Requester, simulation_timestep: f64) -> Result<CreateSimulationTimestepFeagiRequestMessageResponse, CreateSimulationTimestepFeagiRequestMessageError> {
    let request = BurstEngineRequests::CreateSimulationTimestep(CreateSimulationTimestepFeagiRequestMessage { simulation_timestep });
    let BurstEngineResponses::CreateSimulationTimestep(response) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("wrong response") };
    response
}

fn edit_config(requester: &mut Requester, burst_frequency_hz: Option<f64>) -> Result<EditConfigFeagiRequestMessageResponse, EditConfigFeagiRequestMessageError> {
    let request = BurstEngineRequests::EditConfig(EditConfigFeagiRequestMessage { burst_frequency_hz });
    let BurstEngineResponses::EditConfig(response) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("wrong response") };
    response
}

/// The timestep, checked to agree with the config
fn read_timestep(requester: &mut Requester) -> f64 {
    let request = BurstEngineRequests::ReadSimulationTimestep(ReadSimulationTimestepFeagiRequestMessage {});
    let BurstEngineResponses::ReadSimulationTimestep(Ok(timestep)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    let request = BurstEngineRequests::ReadConfig(ReadConfigFeagiRequestMessage {});
    let BurstEngineResponses::ReadConfig(Ok(config)) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("not read") };
    assert_eq!(config.burst_interval_seconds, timestep.simulation_timestep);
    timestep.simulation_timestep
}

#[test]
fn burst_rate_is_set_on_the_genome_and_the_connectome() {
    let rates = burst_rates_set_by(|requester| {
        set_timestep(requester, 0.1).unwrap();
        assert_eq!(read_timestep(requester), 0.1);

        let config = edit_config(requester, Some(50.0)).unwrap();
        assert_eq!(config.burst_interval_seconds, 0.02);
        assert_eq!(read_timestep(requester), 0.02);

        // Nothing to change
        assert_eq!(edit_config(requester, None).unwrap().burst_interval_seconds, 0.02);
    });
    // The genome's own rate on load, then the changes. Neither reads nor the empty edit ask
    // anything of the connectome
    assert_eq!(rates, [hz(GENOME_RATE), hz(10.0), hz(50.0)]);
}

#[test]
fn invalid_burst_rates_change_nothing() {
    let rates = burst_rates_set_by(|requester| {
        let before = read_timestep(requester);
        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(set_timestep(requester, invalid), Err(CreateSimulationTimestepFeagiRequestMessageError::InvalidTimestep)));
            assert!(matches!(edit_config(requester, Some(invalid)), Err(EditConfigFeagiRequestMessageError::InvalidFrequency)));
        }
        assert_eq!(read_timestep(requester), before);
    });
    assert_eq!(rates, [hz(GENOME_RATE)]);
}

#[test]
fn genome_keeps_its_burst_rate_if_the_connectome_is_gone() {
    let (requester, connectome) = stand_in_connectome_with(StandInControls { gone_once_loaded: true, ..Default::default() });
    with_worker_on(Default::default(), requester, |requester| {
        connectome.join().unwrap();
        let before = read_timestep(requester);
        assert!(matches!(set_timestep(requester, 0.1), Err(CreateSimulationTimestepFeagiRequestMessageError::ConnectomeNotResponding)));
        assert!(matches!(edit_config(requester, Some(50.0)), Err(EditConfigFeagiRequestMessageError::ConnectomeNotResponding)));
        assert_eq!(read_timestep(requester), before);
    });
}
