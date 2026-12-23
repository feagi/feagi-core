//! A single Engine NPU. The NPU / Burst Loop and the engine run on the same thread, as theres
//! no point taking the performance hit the divide the two.

use crate::timing::std_impls::NPUTimings;
use crate::worker_commands::{ConnectomeRequester, ConnectomeResponder, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditTimeBudget};
use burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationSupport};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::neuron_io::{BurstEngineNeuronIo, BurstLoopNeuronIo};
use crate::npu_workers::neuron_io_stage::NeuronIoStage;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use feagi_basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::{FeagiWorkerCommandRouter, FeagiWorkerExit};
use feagi_basis::target_frequency::TargetFrequency;
use std::marker::PhantomData;
use std::ops::ControlFlow;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;

/// How many commands can be in queue on this worker at one time
const COMMAND_QUEUE_LENGTH: usize = 2;

/// How many connectome requests can be in queue on this worker at one time
const CONNECTOME_REQUEST_QUEUE_LENGTH: usize = 8;

/// How long the worker sleeps while paused when no command or connectome request is waiting.
/// Bounds how late one is handled while paused
const PAUSED_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_millis(1);

/// How many visualizations the visualization channel holds. One for the listener to read while the
/// engine writes the other
const VISUALIZATION_CHANNEL_SLOTS: usize = 2;

/// Responsible for spawning a neuron processor running a single burst engine. The engine is
/// initialized on the worker's own thread, so only its init parameters need to be `Send`
pub struct NeuronProcessorSingleEngineWorkerBuilder<
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS>
> {
    /// The rate the burst loop starts ticking at
    pub initial_target_frequency: TargetFrequency,
    /// The rate bursts start sending visualization at
    pub initial_visualization_frequency: TargetFrequency,
    /// What the burst engine is initialized from
    pub engine_init_parameters: Engine::InitParameters,
    /// Where input from outside of the brain comes from and where firing goes, if bodies can be connected
    pub neuron_io: Option<BurstLoopNeuronIo<FIQ>>,
}

// This is STD thread only for the time being
impl<FIQ, VIS, Engine> FeagiWorkerBuilder<FeagiStdThreadSpawner> for NeuronProcessorSingleEngineWorkerBuilder<FIQ, VIS, Engine>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS> + BurstEngineNeuronIo<FIQ>
{
    type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;
    /// From `spawn_related_channel_pairs`, the visualization transmitter, handed to the engine, and
    /// the connectome responder, answered by the worker
    type BuildInputs = (VIS::VisualizationTransmitter, ConnectomeResponder<FIQ, SingleEngineIndexing>);
    type BuildOutputs = ();
    /// The visualization channel, whose receiver goes to whatever listens to visualization, and the
    /// connectome channel, whose requester goes to whatever controls and edits the connectome
    type RequiredChannelPairs = (
        (AllocVisualizationTransmitter<FIQ>, AllocVisualizationReceiver<FIQ>),
        (ConnectomeRequester<FIQ, SingleEngineIndexing>, ConnectomeResponder<FIQ, SingleEngineIndexing>),
    );
    type WorkerCommandHandler = SingleEngineWorkerProcessor<FIQ, VIS, Engine>;
    type WorkerStartError = NeuronProcessorSingleEngineWorkerBuilderError<Engine::InitError>;


    fn build_worker(
        self,
        spawner: &FeagiStdThreadSpawner,
        inputs: Self::BuildInputs
    ) -> Result<
        (
            FeagiWorker<FeagiStdThreadSpawner, Self::ChannelBackend,
                <Self::WorkerCommandHandler as FeagiWorkerCommandProcessor>::CustomRequest,
                <Self::WorkerCommandHandler as FeagiWorkerCommandProcessor>::CustomResponse>,
            Self::BuildOutputs
        ),
        WorkerStartError<Self::WorkerStartError>>
    {
        let (visualization_transmitter, connectome_responder) = inputs;
        let (cmd_requester, cmd_responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(COMMAND_QUEUE_LENGTH);
        let (init_result_sender, init_result_receiver) = std::sync::mpsc::sync_channel(1);
        let Self {
            initial_target_frequency,
            initial_visualization_frequency,
            engine_init_parameters,
            neuron_io,
        } = self;

        let handle = spawner.spawn_worker(move || async move {
            // Index will always be zero
            let engine = match Engine::init_burst_engine(engine_init_parameters, BurstEngineIndex(0), visualization_transmitter).await {
                Ok(engine) => {
                    // The builder only stops waiting by receiving, so this cannot fail
                    let _ = init_result_sender.send(Ok(()));
                    engine
                }
                Err(error) => {
                    let _ = init_result_sender.send(Err(error));
                    return;
                }
            };
            let handler = SingleEngineWorkerProcessor::new(
                engine,
                initial_target_frequency,
                initial_visualization_frequency,
                false);
            burst_loop(cmd_responder, connectome_responder, handler, NeuronIoStage::new(neuron_io)).await
        })?;

        match init_result_receiver.recv() {
            Ok(Ok(())) => Ok((FeagiWorker::new(cmd_requester, handle), ())),
            Ok(Err(error)) => Err(WorkerStartError::WorkerError(NeuronProcessorSingleEngineWorkerBuilderError::EngineInit(
                error,
            ))),
            // The thread exited (panicked) before reporting
            Err(_) => Err(WorkerStartError::WorkerError(
                NeuronProcessorSingleEngineWorkerBuilderError::WorkerExitedDuringInit,
            )),
        }
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {
        (
            FeagiChannelAllocBuilder::create_channels(VISUALIZATION_CHANNEL_SLOTS),
            FeagiRequestResponseChannelsAllocBackend::create_channels(CONNECTOME_REQUEST_QUEUE_LENGTH),
        )
    }
}




//region Processor

/// The state of the single engine NPU that its connectome requests act upon. Holds only settings; the burst
/// loop owns the schedule and reads these each tick
pub struct SingleEngineWorkerProcessor<FIQ, VIS, Engine>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS>,
{
    burst_frequency: TargetFrequency,
    visualization_frequency: TargetFrequency,
    /// While paused, no bursts run and the worker only waits for commands and connectome requests
    paused: bool,
    /// The connectome was just dropped, and the loop has to forget what it holds about it
    has_cleared: bool,
    burst_engine: Engine,
    _types: PhantomData<fn() -> (FIQ, VIS)>,
}

impl<FIQ, VIS, Engine> SingleEngineWorkerProcessor<FIQ, VIS, Engine>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS>,
{
    fn new(burst_engine: Engine, burst_frequency: TargetFrequency, visualization_frequency: TargetFrequency, paused: bool) -> Self {
        Self {
            burst_frequency,
            visualization_frequency,
            paused,
            has_cleared: false,
            burst_engine,
            _types: PhantomData,
        }
    }

    /// Acts upon a connectome request. The burst loop reads both rates each tick, so a rate set
    /// here applies from the next tick
    async fn handle_connectome_request(
        &mut self,
        request: NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>,
    ) -> NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing> {
        match request {
            NeuralProcessingUnitRequest::Nothing => NeuralProcessingUnitResultant::Nothing,
            NeuralProcessingUnitRequest::BurstRate(burst_rate) => {
                self.burst_frequency = burst_rate;
                NeuralProcessingUnitResultant::BurstRate
            }
            NeuralProcessingUnitRequest::VisualizationRate(vis_rate) => {
                self.visualization_frequency = vis_rate;
                NeuralProcessingUnitResultant::VisualizationRate
            }
            NeuralProcessingUnitRequest::Pause => {
                self.paused = true;
                NeuralProcessingUnitResultant::Paused
            }
            NeuralProcessingUnitRequest::Resume => {
                self.paused = false;
                NeuralProcessingUnitResultant::Resumed
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(i, edit) => {
                // NOTE: System will pause when edits that change something are submitted, and must be unpaused after
                if edit.pauses_bursting() {
                    self.paused = true;
                }

                // index is irrelevant, just return it
                NeuralProcessingUnitResultant::ConnectomeEdit(i, self.burst_engine.run_connectome_edit(edit).await)
            }
            NeuralProcessingUnitRequest::Clear => {
                if !self.burst_engine.clear() {
                    return NeuralProcessingUnitResultant::CannotClear;
                }
                self.paused = true;
                self.has_cleared = true;
                NeuralProcessingUnitResultant::Cleared
            }
            // TODO Vectorization
            /*
            NeuralProcessingUnitRequest::ConnectomeEdits(edits) => {
                self.paused = true; // NOTE: System will pause when edits are submitted, and must be unpaused after
                let mut successfuls = vec![];
                for (engine_index, edit) in edits {
                    let result = self.burst_engine.handle_connectome_edit_enum(edit).await;
                    match result {
                        Ok(r) => {
                            successfuls.push(r);
                        }
                        Err(e) => {
                            return NeuralProcessingUnitResultant::ConnectomeEdits(
                                Err(ConnectomeEditError::GeneralEngineFailure("TODO fix me", false)), // TODO actual error parsing
                            );
                        }
                    }
                }
                return NeuralProcessingUnitResultant::ConnectomeEdits(Ok(successfuls));
            }
             */
        }
    }
}

/// Only the universal commands. Everything else comes through the connectome channel
impl<FIQ, VIS, Engine> FeagiWorkerCommandProcessor for SingleEngineWorkerProcessor<FIQ, VIS, Engine>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS>,
{
    type CustomRequest = ();
    type CustomResponse = ();

    async fn on_custom(&mut self, _request: Self::CustomRequest) -> Self::CustomResponse {}
}

//endregion

/// Why the single engine neuron processor failed to start
#[derive(Debug, thiserror::Error)]
pub enum NeuronProcessorSingleEngineWorkerBuilderError<InitError: core::error::Error + 'static> {
    #[error("Burst engine failed to init: {0}")]
    EngineInit(#[source] InitError),
    #[error("Worker exited before the burst engine finished initializing")]
    WorkerExitedDuringInit,
}

/// The burst loop of a single engine NPU. Since theres only 1 engine, we just reuse the thread
/// of the NPU anyways. STD is required for this npu, so can be assumed for all engines.
async fn burst_loop<FIQ, VIS, Engine>(
    command_responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    connectome_responder: ConnectomeResponder<FIQ, SingleEngineIndexing>,
    handler: SingleEngineWorkerProcessor<FIQ, VIS, Engine>,
    mut neuron_io: NeuronIoStage<FIQ>,
) where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS> + BurstEngineNeuronIo<FIQ>,
{
    let mut command_router = FeagiWorkerCommandRouter::new(handler, command_responder);
    let mut timings = NPUTimings::new();
    // The rate the engine was last told its time budget for, so it is only told again when that changes
    let mut told_rate: Option<TargetFrequency> = None;

    loop {
        // Scheduled from the previous tick so the rate does not drift
        let burst_frequency = command_router.processor_mut().burst_frequency;
        timings.schedule_next_burst(burst_frequency);
        tell_time_budget(&mut command_router.processor_mut().burst_engine, burst_frequency, &mut told_rate, false).await;

        loop {
            match try_handle_next(&mut command_router, &connectome_responder, &mut neuron_io).await {
                ControlFlow::Continue(true) => continue, // may be more in queue, process immediately
                ControlFlow::Continue(false) => break,   // nothing in queue
                ControlFlow::Break(_) => return,         // stopped or command channel killed
            }
        }

        // While paused, nothing runs on the timer. The worker only handles commands and connectome
        // requests as they arrive
        if command_router.processor_mut().paused {
            while command_router.processor_mut().paused {
                let processor = command_router.processor_mut();
                neuron_io.while_paused(&mut processor.burst_engine, processor.burst_frequency);
                match try_handle_next(&mut command_router, &connectome_responder, &mut neuron_io).await {
                    ControlFlow::Continue(true) => {}
                    ControlFlow::Continue(false) => std::thread::sleep(PAUSED_POLL_INTERVAL),
                    ControlFlow::Break(_) => return,
                }
            }
            // Resumed. Burst now, and schedule the next tick from now rather than catching up
            let burst_frequency = command_router.processor_mut().burst_frequency;
            timings.schedule_next_burst_from_now(burst_frequency);
            // Also starts the engine's schedule over, so the pause is not counted as running time
            tell_time_budget(&mut command_router.processor_mut().burst_engine, burst_frequency, &mut told_rate, true).await;
        }

        let visualization_frequency = command_router.processor_mut().visualization_frequency;
        let send_visualization = timings.take_visualization_due(visualization_frequency);

        let processor = command_router.processor_mut();
        neuron_io.before_burst(&mut processor.burst_engine);
        processor.burst_engine.run_burst(send_visualization).await;
        neuron_io.after_burst(&processor.burst_engine, processor.burst_frequency);

        timings.wait_for_next_burst().await;
    }
}

/// Tells the engine the burst time budget when the rate changed or `always`, without pausing it.
/// The rate is remembered only after the engine answered without error.
async fn tell_time_budget<FIQ, VIS, Engine>(engine: &mut Engine, burst_frequency: TargetFrequency, told_rate: &mut Option<TargetFrequency>, always: bool)
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS>,
{
    if !always && *told_rate == Some(burst_frequency) {
        return;
    }
    let edit = ConnectomeEditTimeBudget(burst_frequency.duration_between_ticks());
    *told_rate = engine.run_connectome_edit(edit.into()).await.is_ok().then_some(burst_frequency);
}

/// Handles up to one command and one connectome request, never waits. Continues with whether
/// either was handled, or breaks with why the worker should exit
async fn try_handle_next<FIQ, VIS, Engine>(
    command_router: &mut FeagiWorkerCommandRouter<FeagiRequestResponseChannelsAllocBackend, SingleEngineWorkerProcessor<FIQ, VIS, Engine>>,
    connectome_responder: &ConnectomeResponder<FIQ, SingleEngineIndexing>,
    neuron_io: &mut NeuronIoStage<FIQ>,
) -> ControlFlow<FeagiWorkerExit, bool>
where
    FIQ: FeagiIndexQuantization,
    VIS: BurstEngineVisualizationSupport,
    Engine: BurstEngine<FIQ, VIS>,
{
    let handled_command = command_router.try_handle_next().await?;

    // An empty channel has nothing to answer. Neither does a closed one, as only the command
    // channel decides when the worker exits
    let processor = command_router.processor_mut();
    let handled_request = connectome_responder
        .try_process_next(async |request| processor.handle_connectome_request(request).await)
        .await
        .is_ok();
    // Right after the request that dropped the connectome, as areas are named by their place in the engine
    if core::mem::take(&mut processor.has_cleared) {
        neuron_io.forget();
    }

    ControlFlow::Continue(handled_command || handled_request)
}
