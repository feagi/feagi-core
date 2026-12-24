use crate::runtimes::brain_server::agent_numbers::create_agent_numbers_channels;
use crate::runtimes::brain_server::health::HealthReporter;
use crate::runtimes::brain_server::request_agents::{AgentInputRequestCategory, AgentRegistrationRequestCategory, RegisteredAgentsRequestCategory};
use crate::runtimes::brain_server::rest_registration::RestRegistration;
use crate::runtimes::brain_server::request_system::{
    ReadCorticalAreaVisualizationSkipRateFeagiRequestMessageResponse, ReadCorticalAreaVisualizationSuppressionThresholdFeagiRequestMessageResponse,
    ReadBeaconSubscribersFeagiRequestMessageResponse, ReadCorticalAreaTypesFeagiRequestMessageResponse, ReadVersionFeagiRequestMessageResponse, ReadVersionsFeagiRequestMessageResponse, SystemRequestCategory, SystemRequests, SystemResponses,
};
use crate::runtimes::brain_server::peripheral_worker::{create_agent_question_channels, start_peripheral_worker, AgentQuestionRequesters, PeripheralWorker, PeripheralWorkerStartError};
use core::convert::Infallible;
use core::future::{pending, poll_fn, Future};
use core::ops::ControlFlow;
use core::pin::{pin, Pin};
use std::collections::HashMap;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use feagi_basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use feagi_basis::target_frequency::{TargetFrequency, TargetFrequencyError};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_connectome::connectome_basis::visualization::BurstVisualizationData;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::create_neuron_io_channels;
use feagi_connectome::connectome_burst::burst_basis::visualization::{AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use feagi_connectome::connectome_burst::npu_workers::std_single_engine::{NeuronProcessorSingleEngineWorkerBuilder, NeuronProcessorSingleEngineWorkerBuilderError};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::brain_summary::create_brain_summary_channels;
use feagi_genome::genome_worker::genome_server::requests::category_structs::{GenomeManagerConfigurables, GenomeManagerRequesters};
use feagi_genome::genome_worker::genome_server::unit_areas::create_unit_areas_channels;
use feagi_genome::genome_worker::genome_server::worker_builder::{GenomeManagerWorkerBuilder, GenomeManagerWorkerBuilderError};
use feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use feagi_interop::transport::rest::server::error::FeagiRestServerError;
use feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use super::old_formats::OldFormats;
use feagi_interop::transport::rest::server::server_std::{StdRestServerBuilder, StdRestServerWorker};
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use feagi_interop::transport::zenoh::zenoh_published_stream::ZenohPublishedStream;
use feagi_interop::transport::zenoh::zenoh_visualization_key::neuron_visualization_key;
use feagi_interop::transport::zenoh::zenoh_worker_builder::{FeagiBuildZenohWorkerError, ZenohStdWorker, ZenohWorkerBuilder};

type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;

/// The version of this crate, which every crate of the workspace has
const FEAGI_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The quantization of the brain server's connectome. Genome files and the migrator use the same one, so that the
/// server can start from them
type FIQ = FeagiIndexQuantizationLegacy;

/// How the burst engine publishes visualization
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;

/// The burst engine the neural processor runs
type BurstEngine = CPURayonBurstEngine<FIQ, Visualization>;

/// The neural processor worker, running the burst engine
type NeuralProcessorWorker = FeagiWorker<FeagiStdThreadSpawner, ChannelBackend, (), ()>;

/// The request categories the REST server serves: the genome manager's, system, which the brain server worker answers
/// itself, and those about agents, which the worker for connected bodies answers
type RestGroup = (
    GenomeManagerRequesters<ChannelBackend>,
    FeagiCategoryRequester<SystemRequestCategory, ChannelBackend>,
    AgentQuestionRequesters,
    FeagiCategoryRequester<AgentRegistrationRequestCategory, ChannelBackend>,
);

/// OpenAPI document of `RestGroup`, written at compile time
#[cfg(feature = "rest_open_api")]
#[allow(long_running_const_eval)] // It ends: the work grows with the number of routes only
const OPEN_API_JSON: &str = feagi_interop::feagi_open_api_json!(RestGroup, ChannelBackend);

/// How many commands can be queued on the brain server worker at once. Only `Stop` is sent
const COMMAND_QUEUE_LENGTH: usize = 1;

/// How many system requests can be queued on the brain server worker at once
const SYSTEM_REQUEST_QUEUE_LENGTH: usize = 4;
/// Of the registrations over REST, which are answered one at a time
const REGISTRATION_QUEUE_LENGTH: usize = 4;

/// How long the brain server worker sleeps when no command or request is waiting. Bounds how
/// late a system request is answered while idle
const IDLE_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_millis(1);

/// How often the neural processor bursts until the genome manager loads its genome, which sets the
/// genome's own rate
const INITIAL_BURST_FREQUENCY_HZ: f64 = 20.0;

/// How often the neural processor sends visualization at launch
const INITIAL_VISUALIZATION_FREQUENCY_HZ: f64 = 20.0;

/// The longest REST request body taken. The old core's server took as much
pub(super) const REST_MAX_BODY_LEN: usize = 2 * 1024 * 1024;

//region Builder

/// Launches the genome manager, a neural processor running a CPU burst engine, a REST server
/// serving the genome manager's and the system request categories, a zenoh worker announcing
/// the brain server on the network and publishing visualization, and a worker connecting bodies to the brain. The worker it builds owns all of them, answers system requests
/// itself, and stops them when stopped
pub struct DesignerBrainServerWorkerBuilder {
    pub rest_server_socket: core::net::SocketAddr,
    /// Which web pages may use the REST server. Pages that are not allowed are refused
    pub rest_web_page_access: WebPageAccess,
    /// Whether an agent that registers gets the areas the genome lacks. On unless turned off
    pub auto_create_missing_cortical_areas: bool,
    pub zenoh_configuration: ZenohConfiguration,
    /// The genome the genome manager starts with
    pub initial_genome: GenomeStorageLiteOrFull<FIQ>,
    /// Decides everything left to chance while the genome runs. The same one at every start makes runs
    /// comparable, another one varies them
    pub run_seed: u64,
}

/// The brain server worker. Stopping it stops the worker for connected bodies, the zenoh worker, the REST server, the genome
/// manager, and the neural processor
pub type DesignerBrainServerWorker = FeagiWorker<FeagiStdThreadSpawner, ChannelBackend, (), ()>;

impl FeagiWorkerBuilder<FeagiStdThreadSpawner> for DesignerBrainServerWorkerBuilder {
    type ChannelBackend = ChannelBackend;
    type BuildInputs = ();
    type BuildOutputs = ();
    type RequiredChannelPairs = ();
    type WorkerCommandHandler = DesignerBrainServerCommandHandler;
    type WorkerStartError = DesignerBrainServerLaunchError;

    fn build_worker(self, spawner: &FeagiStdThreadSpawner, _inputs: Self::BuildInputs) -> Result<(DesignerBrainServerWorker, Self::BuildOutputs), WorkerStartError<Self::WorkerStartError>> {
        let started_at = std::time::SystemTime::now();
        // The genome manager gets the requester of its connectome channel, and the zenoh worker the
        // receiver of its visualization
        let (peripheral_neuron_io, burst_loop_neuron_io) = create_neuron_io_channels();
        let neural_processor_builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, Visualization, BurstEngine> {
            initial_target_frequency: TargetFrequency::new_from_frequency(INITIAL_BURST_FREQUENCY_HZ)
                .map_err(|error| WorkerStartError::WorkerError(error.into()))?,
            initial_visualization_frequency: TargetFrequency::new_from_frequency(INITIAL_VISUALIZATION_FREQUENCY_HZ)
                .map_err(|error| WorkerStartError::WorkerError(error.into()))?,
            engine_init_parameters: CPURayonBurstEngineInitParameters { run_seed: self.run_seed, ..Default::default() },
            neuron_io: Some(burst_loop_neuron_io),
        };
        let ((visualization_transmitter, visualization_receiver), (connectome_requester, connectome_responder)) = neural_processor_builder.spawn_related_channel_pairs();
        let (neural_processor, ()) = neural_processor_builder
            .build_worker(spawner, (visualization_transmitter, connectome_responder))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        // The genome manager makes the request channels of its categories, and keeps the responders
        let (unit_areas_requester, mut unit_areas_responder) = create_unit_areas_channels();
        let rest_unit_areas = unit_areas_responder.add_asker();
        let (brain_summary_requester, brain_summary_responder) = create_brain_summary_channels();
        let genome_manager_builder = GenomeManagerWorkerBuilder::with_genome(self.initial_genome)
            .with_unit_areas(unit_areas_responder)
            .with_brain_summary(brain_summary_responder);
        let (genome_manager_requesters, genome_manager_responders) = genome_manager_builder.spawn_related_channel_pairs();
        let (genome_manager, ()) = genome_manager_builder
            .build_worker(spawner, (genome_manager_responders, connectome_requester))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        // System requests are answered by the brain server worker itself, which keeps the responder
        let (system_requester, system_responder) = SystemRequestCategory::spawn_alloc_requester_responser_pair(SYSTEM_REQUEST_QUEUE_LENGTH);
        let (agent_question_requesters, agent_questions) = create_agent_question_channels();
        let (agent_numbers_requester, agent_numbers_responder) = create_agent_numbers_channels();
        let mut agent_questions = agent_questions.with_agent_numbers(agent_numbers_responder);
        let (registration_requester, registration_calls) = AgentRegistrationRequestCategory::spawn_alloc_requester_responser_pair(REGISTRATION_QUEUE_LENGTH);
        let rest_registration = RestRegistration {
            calls: registration_calls,
            unit_areas: rest_unit_areas,
            cortical_areas: genome_manager_requesters.cortical_area.clone(),
            keeper: agent_questions.add_keeper(),
            creates_missing_areas: self.auto_create_missing_cortical_areas,
        };

        // The REST server gets the requesters, as a group. None of the categories have
        // configurables yet. If it fails to start, the genome manager is dropped here, which
        // disconnects it so it exits on its own
        let configurables = (
            GenomeManagerConfigurables::without_configurables(),
            SystemRequestCategory::EMPTY_CONFIGURABLES.expect("the system category declares no configurables"),
            (
                RegisteredAgentsRequestCategory::EMPTY_CONFIGURABLES.expect("the category of registered agents declares no configurables"),
                AgentInputRequestCategory::EMPTY_CONFIGURABLES.expect("the category of agent input declares no configurables"),
            ),
            AgentRegistrationRequestCategory::EMPTY_CONFIGURABLES.expect("the category of agent registration declares no configurables"),
        );
        #[allow(unused_mut)]
        let mut rest_server_builder = StdRestServerBuilder::<RestGroup, OldFormats>::new(self.rest_server_socket);
        rest_server_builder.web_page_access = self.rest_web_page_access;
        rest_server_builder.max_body_len = Some(REST_MAX_BODY_LEN);
        #[cfg(feature = "rest_open_api")]
        {
            rest_server_builder.open_api_json = Some(OPEN_API_JSON);
        }
        let (rest_server, ()) = rest_server_builder
            .build_worker(spawner, ((genome_manager_requesters, system_requester, agent_question_requesters, registration_requester), configurables))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        // Announces the brain server, and publishes the neural processor's visualization. If it fails
        // to start, the workers above are dropped the same way
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiBrainDesignerMode, true);
        roles.set_role(FeagiRole::FeagiBrainEmbodimentEndpoint, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);
        let zenoh_builder = ZenohWorkerBuilder::new(self.zenoh_configuration, flags);
        let node_id = zenoh_builder.feagi_node_id();
        let visualization_stream = ZenohPublishedStream::new(
            neuron_visualization_key(node_id).as_str().to_string(),
            visualization_receiver,
            BurstVisualizationData::<FIQ>::to_packet,
        );
        let (mut zenoh, ()) = zenoh_builder
            .build_worker(spawner, Some(visualization_stream))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        let peripherals = block_on_thread(start_peripheral_worker(spawner, &mut zenoh, node_id, peripheral_neuron_io, unit_areas_requester, agent_questions, self.auto_create_missing_cortical_areas))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        let (command_requester, command_responder) = ChannelBackend::create_channels(COMMAND_QUEUE_LENGTH);
        let handler = DesignerBrainServerCommandHandler {
            system: Some(system_responder),
            health: HealthReporter::new(brain_summary_requester, agent_numbers_requester, started_at),
            genome_manager,
            neural_processor,
            rest_server,
            peripherals,
            zenoh,
        };
        let handle = spawner.spawn_worker(move || server_runtime(command_responder, handler, rest_registration))?;
        Ok((FeagiWorker::new(command_requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {}
}

//endregion

//region Worker

/// Holds the workers the brain server runs and the system responder, and stops them when the
/// brain server is stopped
pub struct DesignerBrainServerCommandHandler {
    /// Taken when stopping, so system requests are no longer answered
    system: Option<FeagiCategoryResponder<SystemRequestCategory, ChannelBackend>>,
    health: HealthReporter,
    genome_manager: FeagiWorker<FeagiStdThreadSpawner, ChannelBackend, (), ()>,
    neural_processor: NeuralProcessorWorker,
    rest_server: StdRestServerWorker,
    peripherals: PeripheralWorker,
    zenoh: ZenohStdWorker,
}

impl FeagiWorkerCommandProcessor for DesignerBrainServerCommandHandler {
    type CustomRequest = ();
    type CustomResponse = ();

    /// Agents are told first, while they can still be reached. Then Zenoh is stopped, so other nodes see the brain server leave before it stops serving.
    /// Then the REST server, so no new requests reach the genome manager while it stops. The
    /// genome manager is stopped before the neural processor, so none of its requests are cut off
    async fn on_stop(&mut self) {
        // A worker that already exited can't be stopped, but is stopped all the same
        let _ = self.peripherals.stop().await;
        let _ = self.zenoh.stop().await;
        // System requests are answered on this worker, which is busy stopping. Dropping the
        // responder fails any the REST server is waiting on, so it is free to stop
        self.system = None;
        let _ = self.rest_server.stop().await;
        let _ = self.genome_manager.stop().await;
        let _ = self.neural_processor.stop().await;
    }

    async fn on_custom(&mut self, _request: ()) {}
}

impl DesignerBrainServerCommandHandler {
    /// Answers the next queued system request, if there is one. Returns whether one was answered
    async fn answer_system_request(&mut self) -> bool {
        let Some(system) = &self.system else {
            return false;
        };
        // An empty or closed channel just has nothing to answer
        system.try_process_next(async |request| system_response(&request, &mut self.health)).await.is_ok()
    }
}

/// The response to a system request
// TODO the visualization settings are placeholders, and what is not handled yet is answered as not implemented, so
// requesters don't wait forever
fn system_response(request: &SystemRequests, health: &mut HealthReporter) -> SystemResponses {
    match request {
        SystemRequests::ReadHealthCheck(_) => SystemResponses::ReadHealthCheck(Ok(health.report())),
        SystemRequests::ReadCorticalAreaVisualizationSkipRate(_) => {
            SystemResponses::ReadCorticalAreaVisualizationSkipRate(Ok(ReadCorticalAreaVisualizationSkipRateFeagiRequestMessageResponse { skip_rate: 1 }))
        }
        SystemRequests::ReadCorticalAreaVisualizationSuppressionThreshold(_) => SystemResponses::ReadCorticalAreaVisualizationSuppressionThreshold(Ok(
            ReadCorticalAreaVisualizationSuppressionThresholdFeagiRequestMessageResponse { threshold: 1 },
        )),
        // Programs also ask this to see whether FEAGI is alive, so it is answered without waiting for the brain
        SystemRequests::ReadVersion(_) => SystemResponses::ReadVersion(Ok(ReadVersionFeagiRequestMessageResponse { version: FEAGI_VERSION.to_string() })),
        SystemRequests::ReadVersions(_) => SystemResponses::ReadVersions(Ok(ReadVersionsFeagiRequestMessageResponse {
            versions: HashMap::from([("feagi".to_string(), FEAGI_VERSION.to_string())]),
        })),
        // The old interface's fixed list
        SystemRequests::ReadCorticalAreaTypes(_) => SystemResponses::ReadCorticalAreaTypes(Ok(ReadCorticalAreaTypesFeagiRequestMessageResponse {
            types: ["Sensory", "Motor", "Custom", "Memory", "Core"].map(String::from).to_vec(),
        })),
        // Nothing can subscribe to the beacon, so there are none, as the old interface also answered
        SystemRequests::ReadBeaconSubscribers(_) => {
            SystemResponses::ReadBeaconSubscribers(Ok(ReadBeaconSubscribersFeagiRequestMessageResponse { subscribers: Vec::new() }))
        }
        _ => SystemRequestCategory::not_implemented_response(request),
    }
}

/// Answers the calls that wait on another worker. It is polled beside the rest of this worker's work, so the health check and
/// commands are answered while one waits. Each category with such calls has a loop of its own here, which owns the responder, takes
/// one request after another with `async_process_next` and then pends. `polled_beside` joins several. None of them is dropped before
/// the worker stops, so no request is received and then dropped
async fn answer_slow_calls(mut registration: RestRegistration<FIQ>) -> Infallible {
    // Ends only when the channel is closed
    while registration.answer_next().await {}
    pending().await
}

/// Runs `work` to its end, moving `beside` on each time `work` is polled
async fn polled_beside<Output>(work: impl Future<Output = Output>, mut beside: Pin<&mut impl Future<Output = Infallible>>) -> Output {
    let mut work = pin!(work);
    poll_fn(|context| {
        // It never ends
        let _ = beside.as_mut().poll(context);
        work.as_mut().poll(context)
    })
    .await
}

/// Answers commands and system requests until stopped (or its handle is dropped). A stop is handled in here, and waits for the REST
/// server, which may wait for a slow call. Returning drops the slow calls and their responders, which fails what still waits for them
async fn serve_until_stopped(
    commands: &mut FeagiWorkerCommandRouter<ChannelBackend, DesignerBrainServerCommandHandler>,
    slow_calls: impl Future<Output = Infallible>,
) {
    let mut slow_calls = pin!(slow_calls);
    loop {
        let ControlFlow::Continue(mut busy) = polled_beside(commands.try_handle_next(), slow_calls.as_mut()).await else {
            break;
        };

        busy |= commands.processor_mut().answer_system_request().await;

        if !busy {
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    }
}

/// Answers commands and system requests until stopped (or its handle is dropped), then waits
/// for the workers it runs to exit
async fn server_runtime(
    command_responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    handler: DesignerBrainServerCommandHandler,
    registration: RestRegistration<FIQ>,
) {
    let mut commands = FeagiWorkerCommandRouter::new(handler, command_responder);
    serve_until_stopped(&mut commands, answer_slow_calls(registration)).await;

    // If the brain server's handle was dropped without stopping, joining drops each worker's
    // handle first, so they exit too. The system responder goes first, so a REST request
    // waiting on it fails rather than holding the REST server up
    let DesignerBrainServerCommandHandler { system, health: _, genome_manager, neural_processor, rest_server, peripherals, zenoh } =
        commands.into_processor();
    drop(system);
    let _ = peripherals.join();
    let _ = zenoh.join();
    let _ = rest_server.join();
    let _ = genome_manager.join();
    let _ = neural_processor.join();
}

//endregion

#[derive(Debug, thiserror::Error)]
pub enum DesignerBrainServerLaunchError {
    #[error("Genome manager failed to start: {0}")]
    GenomeManager(#[from] WorkerStartError<GenomeManagerWorkerBuilderError>),
    #[error("Neural processor failed to start: {0}")]
    NeuralProcessor(#[from] WorkerStartError<NeuronProcessorSingleEngineWorkerBuilderError<CPURayonBurstEngineInitError>>),
    #[error("REST server failed to start: {0}")]
    RestServer(#[from] WorkerStartError<FeagiRestServerError>),
    #[error("Zenoh worker failed to start: {0}")]
    Zenoh(#[from] WorkerStartError<FeagiBuildZenohWorkerError>),
    #[error("The worker for connected bodies failed to start: {0}")]
    Peripherals(#[from] PeripheralWorkerStartError),
    #[error("Brain server worker failed to start: {0}")]
    Spawn(#[from] FeagiWorkerSpawnError),
    #[error("Neural processor rate is invalid: {0}")]
    InvalidFrequency(#[from] TargetFrequencyError),
}
