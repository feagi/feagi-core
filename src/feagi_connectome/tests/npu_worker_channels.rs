#![cfg(feature = "burst-cpu")]

use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditNothing, ConnectomeEditResultantEnum};
use crate::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use crate::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;

type FIQ = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;
type Worker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;
type Request = NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>;
type Resultant = NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>;

fn start_worker() -> (Worker, ConnectomeRequester<FIQ, SingleEngineIndexing>, AllocVisualizationReceiver<FIQ>) {
    let frequency = TargetFrequency::new_from_frequency(100.0).unwrap();
    let builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, Visualization, CPURayonBurstEngine<FIQ, Visualization>> {
        initial_target_frequency: frequency,
        initial_visualization_frequency: frequency,
        engine_init_parameters: CPURayonBurstEngineInitParameters::default(),
        neuron_io: None,
    };
    let ((visualization_transmitter, visualization_receiver), (requester, responder)) = builder.spawn_related_channel_pairs();
    let (worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (visualization_transmitter, responder)).unwrap();
    (worker, requester, visualization_receiver)
}

#[test]
fn connectome_requests_are_answered_while_running_and_paused() {
    let (mut worker, mut requester, _visualization) = start_worker();
    let mut request = |request: Request| block_on_thread(requester.make_request(request)).unwrap();

    let rate = TargetFrequency::new_from_frequency(200.0).unwrap();
    assert!(matches!(request(Request::BurstRate(rate)), Resultant::BurstRate));
    assert!(matches!(request(Request::VisualizationRate(rate)), Resultant::VisualizationRate));

    assert!(matches!(request(Request::Pause), Resultant::Paused));
    assert!(matches!(request(Request::BurstRate(rate)), Resultant::BurstRate));
    assert!(matches!(request(Request::Resume), Resultant::Resumed));

    // Pauses on its own
    assert!(matches!(
        request(Request::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditEnum::Nothing(ConnectomeEditNothing))),
        Resultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::Nothing(_)))
    ));
    assert!(matches!(request(Request::Resume), Resultant::Resumed));

    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
}

#[test]
fn worker_can_be_stopped_while_paused() {
    let (mut worker, mut requester, _visualization) = start_worker();
    block_on_thread(requester.make_request(Request::Pause)).unwrap();

    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
    assert!(block_on_thread(requester.make_request(Request::Nothing)).is_err());
}

/// Only the command channel decides when the worker exits
#[test]
fn worker_outlives_its_connectome_requester() {
    let (mut worker, requester, _visualization) = start_worker();
    drop(requester);
    std::thread::sleep(std::time::Duration::from_millis(50));

    // Errors if the worker already exited
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
}

/// Holding a connectome requester doesn't keep the worker running
#[test]
fn worker_exits_once_its_handle_is_dropped() {
    let (worker, mut requester, _visualization) = start_worker();
    worker.join().unwrap();
    assert!(block_on_thread(requester.make_request(Request::Nothing)).is_err());
}
