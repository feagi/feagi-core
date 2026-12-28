use core::net::SocketAddr;
use crate::feagi_interop::transport::start_errors::{same_address, SERVER_SET_UP_FAILED};
use crate::basis::parallelism::feagi_signal::implementations::std_signal::FeagiSignalStdBackend;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::runtimes::brain_server::agent_numbers::create_agent_numbers_channels;
use super::served::{create_old_calls, old_call_configurables, Forms, OldCallRequesters, OldCallsWork, Uploads};
use crate::runtimes::brain_server::health::HealthReporter;
use crate::runtimes::brain_server::rest_refusals::BrainRefusals;
use crate::feagi_genome::genome_worker::genome_file_worker::GenomeLoading;
use crate::feagi_genome::genome_worker::genome_load::{create_load_step_channels, BuiltInGenomes};
use crate::runtimes::brain_server::request_agents::{AgentInputRequestCategory, AgentRegistrationRequestCategory, RegisteredAgentsRequestCategory};
use crate::runtimes::brain_server::rest_registration::RestRegistration;
use crate::runtimes::brain_server::request_network::{connection_info, AdvertisedAddresses, ReadConnectionInfoFeagiRequestMessageResponse, NetworkRequestCategory, NetworkRequests, NetworkResponses};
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
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use crate::basis::target_frequency::{TargetFrequency, TargetFrequencyError};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_basis::visualization::BurstVisualizationData;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::create_neuron_io_channels;
use crate::feagi_connectome::connectome_burst::burst_basis::visualization::{AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use crate::feagi_connectome::connectome_burst::npu_workers::std_single_engine::{NeuronProcessorSingleEngineWorkerBuilder, NeuronProcessorSingleEngineWorkerBuilderError};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_file_worker::{GenomeFileWorkerBuilder, UploadCalls};
use crate::feagi_genome::genome_worker::genome_server::brain_summary::create_brain_summary_channels;
use crate::feagi_genome::genome_worker::genome_server::genome_copy::create_genome_copy_channels;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeFileRequestCategory;
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::{GenomeManagerConfigurables, GenomeManagerRequesters};
use crate::feagi_genome::genome_worker::genome_server::unit_areas::create_unit_areas_channels;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::{GenomeManagerWorkerBuilder, GenomeManagerWorkerBuilderError};
use crate::feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use crate::feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use crate::feagi_interop::transport::rest::server::error::FeagiRestServerError;
use crate::feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use crate::feagi_interop::transport::rest::server::server_std::{StdRestServerBuilder, StdRestServerWorker};
use crate::feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use crate::feagi_agent_loop::keys::{ALL_BRAIN_FRAME_KEYS, ALL_MOTOR_KEYS};
use crate::feagi_interop::transport::zenoh::zenoh_published_stream::ZenohPublishedStream;
use crate::feagi_interop::transport::zenoh::zenoh_visualization_key::neuron_visualization_key;
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::{FeagiBuildZenohWorkerError, ZenohStdWorker, ZenohWorkerBuilder};

type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;

/// The version of this crate, which every crate of the workspace has
const FEAGI_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The quantization of the brain server's connectome. Genome files and the migrator use the same one, so that the
/// server can start from them
pub(super) type FIQ = FeagiIndexQuantizationLegacy;

/// How the burst engine publishes visualization
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;

/// The burst engine the neural processor runs
type BurstEngine = CPURayonBurstEngine<FIQ, Visualization>;

/// The neural processor worker, running the burst engine
type NeuralProcessorWorker = FeagiWorker<FeagiStdThreadSpawner, ChannelBackend, (), ()>;

type UploadCategory = <Uploads as UploadCalls>::Category;

/// The request categories the REST server serves: [`OldCallRequesters`], which the brain server worker answers or sends on to the genome
/// manager, genome files and uploads, which the file worker answers, the genome manager's, system, which the brain server worker answers
/// itself, those about agents, which the worker for connected bodies answers, and network, which the brain server worker answers itself.
/// The first are the old edits of areas and all calls about mappings and rules, and none without the old formats.
///
/// Order matters: the first category that has a path answers it. The first shares paths with the genome manager's, so it has to stay
/// before it
type RestGroup = (
    OldCallRequesters,
    (FeagiCategoryRequester<GenomeFileRequestCategory, ChannelBackend>, FeagiCategoryRequester<UploadCategory, ChannelBackend>),
    GenomeManagerRequesters<ChannelBackend>,
    FeagiCategoryRequester<SystemRequestCategory, ChannelBackend>,
    AgentQuestionRequesters,
    FeagiCategoryRequester<AgentRegistrationRequestCategory, ChannelBackend>,
    FeagiCategoryRequester<NetworkRequestCategory, ChannelBackend>,
);

/// [`RestGroup`] without [`OldCallRequesters`], as the genome manager's own categories describe the same paths, but for the old calls
/// about IO plates, which have paths of their own
#[cfg(any(test, feature = "rest_open_api"))]
type DocumentedGroup = super::served::Documented<CoreCalls>;

#[cfg(any(test, feature = "rest_open_api"))]
type CoreCalls = (
    (FeagiCategoryRequester<GenomeFileRequestCategory, ChannelBackend>, FeagiCategoryRequester<UploadCategory, ChannelBackend>),
    GenomeManagerRequesters<ChannelBackend>,
    FeagiCategoryRequester<SystemRequestCategory, ChannelBackend>,
    AgentQuestionRequesters,
    FeagiCategoryRequester<AgentRegistrationRequestCategory, ChannelBackend>,
    FeagiCategoryRequester<NetworkRequestCategory, ChannelBackend>,
);

/// OpenAPI document of `DocumentedGroup`, written at compile time
#[cfg(feature = "rest_open_api")]
#[allow(long_running_const_eval)] // It ends: the work grows with the number of routes only
const OPEN_API_JSON: &str = crate::feagi_interop::feagi_open_api_json!(DocumentedGroup, ChannelBackend);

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
    /// Which web pages may use the REST server. Pages that are not allowed are refused. Whoever can reach the server can read the
    /// IDs of the agents there, and use them
    pub rest_web_page_access: WebPageAccess,
    /// Whether an agent that registers gets the areas the genome lacks. On unless turned off
    pub auto_create_missing_cortical_areas: bool,
    pub zenoh_configuration: ZenohConfiguration,
    /// Where others reach the REST server and Zenoh, told to the programs that ask
    ///
    /// Set `zenoh` to the address and port where other programs reach FEAGI's live data. Without it, they can't find it.
    pub advertised_addresses: AdvertisedAddresses,
    /// The genome the genome manager starts with
    pub initial_genome: GenomeStorageLiteOrFull<FIQ>,
    /// Decides everything left to chance while the genome runs. The same one at every start makes runs
    /// comparable, another one varies them
    pub run_seed: u64,
    /// Where `genome/save` without a path writes to, below `cache/.genome`. Without one, a path has to be named
    pub data_folder: Option<std::path::PathBuf>,
    /// The genomes that `genome/upload/barebones` and `essential` load. Without them those are refused
    pub built_in_genomes: BuiltInGenomes,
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
        // Both are TCP ports. Port 0 takes a free one, so two of those never meet
        if self.rest_server_socket.port() != 0 && self.zenoh_configuration.ws_server_bind() == Some(self.rest_server_socket) {
            return Err(WorkerStartError::WorkerError(DesignerBrainServerLaunchError::SameAddress(self.rest_server_socket)));
        }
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
        let (genome_copy_requester, genome_copy_responder) = create_genome_copy_channels::<FIQ>();
        // The genome manager says when there is no brain to work on, and the genome file worker when it writes a file
        let (state_notifier, state_listener) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
        let (file_state_notifier, file_state_listener) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
        let (saving_notifier, saving_listener) = FeagiSignalStdBackend::create_signal_pair::<bool>();
        // Loading a genome is the file worker's too. The manager only swaps the brains for it
        let (load_step_requester, load_step_responder) = create_load_step_channels::<FIQ>();
        let (old_brain_gone_notifier, old_brain_gone_listener) = FeagiSignalStdBackend::create_signal_pair::<()>();
        let loading = GenomeLoading {
            steps: load_step_requester,
            old_brain_gone: old_brain_gone_listener,
            brain_access: file_state_listener,
            connectome: connectome_requester.clone(),
            built_in_genomes: self.built_in_genomes,
        };
        let genome_manager_builder = GenomeManagerWorkerBuilder::with_genome(self.initial_genome)
            .with_genome_copies(genome_copy_responder)
            .with_state_signal(state_notifier)
            .with_file_state_signal(file_state_notifier)
            .with_saving_signal(saving_listener)
            .with_unit_areas(unit_areas_responder)
            .with_load_steps(load_step_responder, old_brain_gone_notifier)
            .with_brain_summary(brain_summary_responder);
        let (genome_manager_requesters, genome_manager_responders) = genome_manager_builder.spawn_related_channel_pairs();
        let (genome_manager, ()) = genome_manager_builder
            .build_worker(spawner, (genome_manager_responders, connectome_requester))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        let (old_call_requesters, old_calls) = create_old_calls(&genome_manager_requesters);

        // Genome files have a worker of their own, as writing one takes too long for the genome manager. It asks the
        // manager for a copy of the genome
        let genome_file_builder = GenomeFileWorkerBuilder::<FIQ, Uploads>::new(self.data_folder).with_saving_signal(saving_notifier);
        let ((genome_file_requester, genome_file_responder), (upload_requester, upload_responder)) =
            genome_file_builder.spawn_related_channel_pairs();
        let (genome_files, ()) = genome_file_builder
            .build_worker(spawner, (genome_file_responder, upload_responder, genome_copy_requester, loading))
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
        let (network_requester, network_responder) = NetworkRequestCategory::spawn_alloc_requester_responser_pair(SYSTEM_REQUEST_QUEUE_LENGTH);
        let connection_info = connection_info(&self.advertised_addresses, self.zenoh_configuration.ws_server_bind().is_some());

        // The REST server gets the requesters, as a group. None of the categories have
        // configurables yet. If it fails to start, the genome manager is dropped here, which
        // disconnects it so it exits on its own
        let configurables = (
            old_call_configurables(),
            (
                GenomeFileRequestCategory::EMPTY_CONFIGURABLES.expect("the category of genome files declares no configurables"),
                UploadCategory::EMPTY_CONFIGURABLES.expect("the category of uploads declares no configurables"),
            ),
            GenomeManagerConfigurables::without_configurables(),
            SystemRequestCategory::EMPTY_CONFIGURABLES.expect("the system category declares no configurables"),
            (
                RegisteredAgentsRequestCategory::EMPTY_CONFIGURABLES.expect("the category of registered agents declares no configurables"),
                AgentInputRequestCategory::EMPTY_CONFIGURABLES.expect("the category of agent input declares no configurables"),
            ),
            AgentRegistrationRequestCategory::EMPTY_CONFIGURABLES.expect("the category of agent registration declares no configurables"),
            NetworkRequestCategory::EMPTY_CONFIGURABLES.expect("the network category declares no configurables"),
        );
        #[allow(unused_mut)]
        let mut rest_server_builder = StdRestServerBuilder::<RestGroup>::new(self.rest_server_socket).with_forms(Forms::new(agent_question_requesters.0.clone()));
        rest_server_builder.web_page_access = self.rest_web_page_access;
        rest_server_builder.max_body_len = Some(REST_MAX_BODY_LEN);
        #[cfg(feature = "rest_open_api")]
        {
            rest_server_builder.open_api_json = Some(OPEN_API_JSON);
        }
        let (rest_server, ()) = rest_server_builder
            .with_refusals(BrainRefusals::new(state_listener))
            .build_worker(spawner, ((old_call_requesters, (genome_file_requester, upload_requester), genome_manager_requesters, system_requester, agent_question_requesters, registration_requester, network_requester), configurables))
            .map_err(|error| WorkerStartError::WorkerError(error.into()))?;

        // Announces the brain server, and publishes the neural processor's visualization. If it fails
        // to start, the workers above are dropped the same way
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiBrainDesignerMode, true);
        roles.set_role(FeagiRole::FeagiBrainEmbodimentEndpoint, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);
        let mut zenoh_configuration = self.zenoh_configuration;
        // Nothing but this brain tells a body to move, and no motor command goes over a link without protection
        zenoh_configuration.set_own_keys(ALL_BRAIN_FRAME_KEYS, ALL_MOTOR_KEYS);
        let zenoh_builder = ZenohWorkerBuilder::new(zenoh_configuration, flags);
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
        let health = HealthReporter::new(brain_summary_requester, agent_numbers_requester, started_at);
        let handler = DesignerBrainServerCommandHandler {
            genome_manager,
            genome_files,
            neural_processor,
            rest_server,
            peripherals,
            zenoh,
        };
        let slow_calls = SlowCalls { old_calls, registration: rest_registration, system: system_responder, health, network: network_responder, connection_info };
        let handle = spawner.spawn_worker(move || server_runtime(command_responder, handler, slow_calls))?;
        Ok((FeagiWorker::new(command_requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {}
}

//endregion

//region Worker

/// Holds the workers the brain server runs, and stops them when the brain server is stopped
pub struct DesignerBrainServerCommandHandler {
    genome_manager: FeagiWorker<FeagiStdThreadSpawner, ChannelBackend, (), ()>,
    genome_files: FeagiWorker<FeagiStdThreadSpawner, ChannelBackend, (), ()>,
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
        // The REST server may wait for a system request or a slow call, which go on beside this stop
        let _ = self.rest_server.stop().await;
        // Before the genome manager, which it asks
        let _ = self.genome_files.stop().await;
        let _ = self.genome_manager.stop().await;
        let _ = self.neural_processor.stop().await;
    }

    async fn on_custom(&mut self, _request: ()) {}
}

/// The response to a system request
// TODO the visualization settings are placeholders, and what is not handled yet is answered as not implemented, so
// requesters don't wait forever
async fn system_response(request: &SystemRequests, health: &mut HealthReporter) -> SystemResponses {
    match request {
        SystemRequests::ReadHealthCheck(_) => SystemResponses::ReadHealthCheck(Ok(health.report().await)),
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

/// The calls that wait on another worker before they are answered
struct SlowCalls {
    old_calls: OldCallsWork,
    registration: RestRegistration<FIQ>,
    system: FeagiCategoryResponder<SystemRequestCategory, ChannelBackend>,
    /// The health check waits for the worker for connected bodies
    health: HealthReporter,
    network: FeagiCategoryResponder<NetworkRequestCategory, ChannelBackend>,
    /// The addresses don't change while the brain server runs
    connection_info: ReadConnectionInfoFeagiRequestMessageResponse,
}

/// Answers the calls that wait on another worker. It is polled beside the rest of this worker's work, so the health check and
/// commands are answered while one waits. Each category with such calls has a loop of its own here, which owns the responder, takes
/// one request after another with `async_process_next` and then pends. `polled_beside` joins several. None of them is dropped before
/// the worker stops, so no request is received and then dropped
async fn answer_slow_calls(calls: SlowCalls) -> Infallible {
    let SlowCalls { old_calls, mut registration, system, mut health, network, connection_info } = calls;
    // Each loop ends only when its channel is closed, and then nothing more comes
    let registrations = pin!(async {
        while registration.answer_next().await {}
        pending::<Infallible>().await
    });
    let old_calls_and_registrations = pin!(polled_beside(old_calls.answer(), registrations));
    let system_requests = async {
        while system.async_process_next(async |request| system_response(&request, &mut health).await).await.is_ok() {}
        pending::<Infallible>().await
    };
    let network_requests = pin!(async {
        while network
            .async_process_next(async |request| match request {
                NetworkRequests::ReadConnectionInfo(_) => NetworkResponses::ReadConnectionInfo(Ok(connection_info.clone())),
                _ => NetworkRequestCategory::not_implemented_response(&request),
            })
            .await
            .is_ok()
        {}
        pending::<Infallible>().await
    });
    let others = pin!(polled_beside(old_calls_and_registrations, network_requests));
    polled_beside(system_requests, others).await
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

/// Answers commands, and the calls beside them, until stopped (or its handle is dropped). A stop is handled in here, and waits for the REST
/// server, which may wait for a slow call. Returning drops the slow calls and their responders, which fails what still waits for them
async fn serve_until_stopped(
    commands: &mut FeagiWorkerCommandRouter<ChannelBackend, DesignerBrainServerCommandHandler>,
    slow_calls: impl Future<Output = Infallible>,
) {
    let mut slow_calls = pin!(slow_calls);
    loop {
        let ControlFlow::Continue(busy) = polled_beside(commands.try_handle_next(), slow_calls.as_mut()).await else {
            break;
        };

        if !busy {
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    }
}

/// Answers commands and requests until stopped (or its handle is dropped), then waits
/// for the workers it runs to exit
async fn server_runtime(
    command_responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    handler: DesignerBrainServerCommandHandler,
    slow_calls: SlowCalls,
) {
    let mut commands = FeagiWorkerCommandRouter::new(handler, command_responder);
    serve_until_stopped(&mut commands, answer_slow_calls(slow_calls)).await;

    // If the brain server's handle was dropped without stopping, joining drops each worker's
    // handle first, so they exit too. The system responder is gone by now, so a REST request
    // waiting on it fails rather than holding the REST server up
    let DesignerBrainServerCommandHandler { genome_manager, genome_files, neural_processor, rest_server, peripherals, zenoh } =
        commands.into_processor();
    let _ = peripherals.join();
    let _ = zenoh.join();
    let _ = rest_server.join();
    let _ = genome_files.join();
    let _ = genome_manager.join();
    let _ = neural_processor.join();
}

//endregion

/// A server part that can't listen says why itself. What else goes wrong there has no words for people
fn rest_text(error: &WorkerStartError<FeagiRestServerError>) -> String {
    match error {
        WorkerStartError::WorkerError(cause @ FeagiRestServerError::FailedToBindToSocket { .. }) => cause.to_string(),
        _ => SERVER_SET_UP_FAILED.to_string(),
    }
}

fn zenoh_text(error: &WorkerStartError<FeagiBuildZenohWorkerError>) -> String {
    match error {
        WorkerStartError::WorkerError(cause @ FeagiBuildZenohWorkerError::CantListen { .. }) => cause.to_string(),
        _ => SERVER_SET_UP_FAILED.to_string(),
    }
}

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum DesignerBrainServerLaunchError {
    #[error("{}", same_address(.0))]
    SameAddress(SocketAddr),
    #[error(transparent)]
    GenomeManager(#[from] WorkerStartError<GenomeManagerWorkerBuilderError>),
    #[error("{SERVER_SET_UP_FAILED}")]
    GenomeFiles(#[from] WorkerStartError<FeagiWorkerSpawnError>),
    #[error("{SERVER_SET_UP_FAILED}")]
    NeuralProcessor(#[from] WorkerStartError<NeuronProcessorSingleEngineWorkerBuilderError<CPURayonBurstEngineInitError>>),
    #[error("{}", rest_text(.0))]
    RestServer(#[from] WorkerStartError<FeagiRestServerError>),
    #[error("{}", zenoh_text(.0))]
    Zenoh(#[from] WorkerStartError<FeagiBuildZenohWorkerError>),
    #[error("{SERVER_SET_UP_FAILED}")]
    Peripherals(#[from] PeripheralWorkerStartError),
    #[error("{SERVER_SET_UP_FAILED}")]
    Spawn(#[from] FeagiWorkerSpawnError),
    #[error("{SERVER_SET_UP_FAILED}")]
    InvalidFrequency(#[from] TargetFrequencyError),
}

#[cfg(test)]
mod file_worker_stop_tests {
    use super::*;
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::{
        CreateUploadFeagiRequestMessage, GenomeFileUploads, GenomeUploadRequests,
    };
    use crate::feagi_genome::genome_worker::genome_load::{LoadStep, LoadStepDone};
    use crate::feagi_genome::genome_worker::genome_server::genome_copy::{GenomeCopy, GenomeCopyQuestion};
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{
        GenomeFileError, GenomeFileRequests, GenomeLoadError, ReadDownloadFeagiRequestMessage,
    };
    use std::time::Instant;
    use crate::basis::parallelism::block_on_thread;
    use std::sync::mpsc;
    use std::time::Duration;

    /// The server drops the requesters of the file and upload requests before it stops the file worker. The worker has to
    /// wait for that `Stop`: one that ends by itself can miss it, and the server then waits forever
    #[test]
    fn the_file_worker_waits_for_stop_after_its_requesters_are_gone() {
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            let neural_processor = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, Visualization, BurstEngine> {
                initial_target_frequency: TargetFrequency::new_from_frequency(INITIAL_BURST_FREQUENCY_HZ).unwrap(),
                initial_visualization_frequency: TargetFrequency::new_from_frequency(INITIAL_VISUALIZATION_FREQUENCY_HZ).unwrap(),
                engine_init_parameters: CPURayonBurstEngineInitParameters { run_seed: 0, ..Default::default() },
                neuron_io: None,
            };
            let (_, (connectome, _connectome_responder)) = neural_processor.spawn_related_channel_pairs();
            let (steps, _step_responder) = create_load_step_channels::<FIQ>();
            let (_gone_notifier, old_brain_gone) = FeagiSignalStdBackend::create_signal_pair::<()>();
            let (genome, _copies) = create_genome_copy_channels::<FIQ>();
            let (_state_notifier, brain_access) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
            let loading = GenomeLoading { steps, old_brain_gone, brain_access, connectome, built_in_genomes: BuiltInGenomes { barebones: None, essential: None } };
            let builder = GenomeFileWorkerBuilder::<FIQ, GenomeFileUploads>::new(None);
            let ((requester, responder), (upload_requester, upload_responder)) = builder.spawn_related_channel_pairs();
            let (mut worker, ()) = builder
                .build_worker(&FeagiStdThreadSpawner, (responder, upload_responder, genome, loading))
                .expect("the file worker starts");
            drop(requester);
            drop(upload_requester);
            // Long enough for a worker that ends by itself to have ended
            std::thread::sleep(Duration::from_millis(200));
            let _ = done.send(block_on_thread(worker.stop()).map_err(|error| format!("{error:?}")));
        });
        let stopped = finished.recv_timeout(Duration::from_secs(10)).expect("stop returns");
        assert_eq!(stopped, Ok(()));
    }

    /// File requests that keep coming must not keep an upload or `Stop` waiting. The test stands in for the genome manager, and
    /// answers one question of the file worker at a time, so that the next file request is waiting whenever one is answered
    #[test]
    fn file_requests_that_keep_coming_leave_uploads_and_stop_their_turn() {
        const LIMIT: Duration = Duration::from_secs(10);
        let neural_processor = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, Visualization, BurstEngine> {
            initial_target_frequency: TargetFrequency::new_from_frequency(INITIAL_BURST_FREQUENCY_HZ).unwrap(),
            initial_visualization_frequency: TargetFrequency::new_from_frequency(INITIAL_VISUALIZATION_FREQUENCY_HZ).unwrap(),
            engine_init_parameters: CPURayonBurstEngineInitParameters { run_seed: 0, ..Default::default() },
            neuron_io: None,
        };
        let (_, (connectome, _connectome_responder)) = neural_processor.spawn_related_channel_pairs();
        let (steps, step_responder) = create_load_step_channels::<FIQ>();
        let (_gone_notifier, old_brain_gone) = FeagiSignalStdBackend::create_signal_pair::<()>();
        let (genome, copies) = create_genome_copy_channels::<FIQ>();
        let (_access_notifier, brain_access) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
        let loading = GenomeLoading { steps, old_brain_gone, brain_access, connectome, built_in_genomes: BuiltInGenomes { barebones: None, essential: None } };
        let builder = GenomeFileWorkerBuilder::<FIQ, GenomeFileUploads>::new(None);
        let ((requester, responder), (upload_requester, upload_responder)) = builder.spawn_related_channel_pairs();
        let (mut worker, ()) = builder
            .build_worker(&FeagiStdThreadSpawner, (responder, upload_responder, genome, loading))
            .expect("the file worker starts");

        // Two programs that keep downloading. Each ends once the worker is gone
        for _ in 0..2 {
            let mut requester = requester.clone();
            std::thread::spawn(move || {
                while block_on_thread(requester.make_request(GenomeFileRequests::ReadDownload(ReadDownloadFeagiRequestMessage {}))).is_ok() {}
            });
        }
        // Answers one question of the file worker, after time for the other program to send its next request
        let answer_one = |upload_taken: &mut bool| {
            std::thread::sleep(Duration::from_millis(5));
            let _ = block_on_thread(copies.try_process_next(async |_: GenomeCopyQuestion| GenomeCopy { genome: Err(GenomeFileError::NoGenome), left_out: Default::default() }));
            let _ = block_on_thread(step_responder.try_process_next(async |_: LoadStep<FIQ>| {
                *upload_taken = true;
                LoadStepDone(Err(GenomeLoadError::EngineGone))
            }));
        };
        let mut upload_taken = false;
        for _ in 0..10 {
            answer_one(&mut upload_taken);
        }

        let mut upload_requester = upload_requester.clone();
        std::thread::spawn(move || {
            let upload = CreateUploadFeagiRequestMessage { genome: Vec::new(), file_name: None, scope: None };
            let _ = block_on_thread(upload_requester.make_request(GenomeUploadRequests::CreateUpload(upload)));
        });
        let start = Instant::now();
        while !upload_taken {
            assert!(start.elapsed() < LIMIT, "the upload got no turn");
            answer_one(&mut upload_taken);
        }

        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(block_on_thread(worker.stop()).map_err(|error| format!("{error:?}")));
        });
        let start = Instant::now();
        let stopped = loop {
            if let Ok(stopped) = finished.try_recv() {
                break stopped;
            }
            assert!(start.elapsed() < LIMIT, "`Stop` got no turn");
            answer_one(&mut upload_taken);
        };
        assert_eq!(stopped, Ok(()));
    }
}

#[cfg(test)]
mod stalled_save_test;

#[cfg(all(test, feature = "old-formats"))]
mod tests {
    use super::*;
    use crate::runtimes::brain_server::old_formats::{
        create_old_calls_to, OldAreaEditMessage, OldAreaEditRequestCategory, OldAreaEditRequests, OldAreaEditResponses,
    };
    use core::task::Poll;
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::GenomeRequestCategory;
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
        ConnectomeRequestCategory, CorticalAreaRequestCategory, CorticalMappingRequestCategory, MorphologyRequestCategory, ReadInfoFeagiRequestMessage,
        ReadMappingListFeagiRequestMessage,
    };

    /// The old calls that are sent on to these areas. Nothing answers about mappings, rules and the change history
    fn old_calls_to(
        cortical_areas: FeagiCategoryRequester<CorticalAreaRequestCategory, ChannelBackend>,
    ) -> (FeagiCategoryRequester<OldAreaEditRequestCategory, ChannelBackend>, OldCallsWork) {
        let (mappings, _) = CorticalMappingRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (rules, _) = MorphologyRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (genome, _) = GenomeRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (connectome, _) = ConnectomeRequestCategory::spawn_alloc_requester_responser_pair(1);
        let ((old_edits, ..), work) = create_old_calls_to(cortical_areas, mappings, rules, genome, connectome);
        (old_edits, work)
    }

    fn old_edit(name: &str) -> OldAreaEditRequests {
        let body = format!(r#"{{"cortical_id": "X19fcG93ZXI=", "cortical_name": "{name}"}}"#);
        OldAreaEditRequests::EditCorticalArea(OldAreaEditMessage { edit: serde_json::from_str(&body).expect("a body of an old edit") })
    }

    /// Lets the other side of a join run, then goes on
    async fn yield_once() {
        let mut has_yielded = false;
        poll_fn(|context| {
            if std::mem::replace(&mut has_yielded, true) {
                Poll::Ready(())
            } else {
                context.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await
    }

    /// The work beside goes on while old edits wait for the genome, and may itself wait for them, as stopping does for the REST server.
    /// Two edits are answered in the order they came
    #[test]
    fn old_edits_wait_for_the_genome_beside_the_rest_of_the_work() {
        let (cortical_areas, genome) = CorticalAreaRequestCategory::spawn_alloc_requester_responser_pair(2);
        let (old_requester, work) = old_calls_to(cortical_areas);
        let (sent, answered) = std::sync::mpsc::channel();
        let asking = std::thread::spawn(move || {
            let mut old_requester = old_requester;
            for name in ["First", "Second"] {
                let response = block_on_thread(old_requester.make_request(old_edit(name))).expect("answered");
                sent.send(response).expect("the test waits for it");
            }
        });
        let mut slow_calls = pin!(work.answer());
        block_on_thread(polled_beside(
            async {
                for _ in 0..1000 {
                    yield_once().await;
                }
                assert!(answered.try_recv().is_err(), "the genome has not answered yet");
                for _ in 0..2 {
                    while genome.try_process_next(async |request| CorticalAreaRequestCategory::not_implemented_response(&request)).await.is_err() {
                        yield_once().await;
                    }
                    let response = loop {
                        match answered.try_recv() {
                            Ok(response) => break response,
                            Err(_) => yield_once().await,
                        }
                    };
                    assert!(matches!(response, OldAreaEditResponses::EditCorticalArea(Err(_))));
                }
            },
            slow_calls.as_mut(),
        ));
        asking.join().expect("the asking thread did not panic");
    }

    /// The work polled beside only waits for the answer to an old edit and wakes nothing itself, as stopping waits for the REST server.
    /// The genome answers from another thread, so this ends only if every wake-up arrives through its channel
    #[test]
    fn an_old_edit_is_answered_to_work_that_only_waits_for_it() {
        let (cortical_areas, genome) = CorticalAreaRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (mut old_requester, work) = old_calls_to(cortical_areas);
        let genome_side = std::thread::spawn(move || {
            block_on_thread(genome.async_process_next(async |request| CorticalAreaRequestCategory::not_implemented_response(&request))).expect("asked");
        });
        let mut slow_calls = pin!(work.answer());
        let response = block_on_thread(polled_beside(old_requester.make_request(old_edit("First")), slow_calls.as_mut())).expect("answered");
        assert!(matches!(response, OldAreaEditResponses::EditCorticalArea(Err(_))));
        genome_side.join().expect("the genome thread did not panic");
    }

    /// A call about mappings or rules fails on its channel once the genome manager is gone, which the REST server answers with 503, as it
    /// does for the calls it sends to the genome manager itself
    #[test]
    fn mapping_and_rule_calls_fail_once_the_genome_manager_is_gone() {
        let (cortical_areas, _) = CorticalAreaRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (mappings, _) = CorticalMappingRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (rules, _) = MorphologyRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (genome, _) = GenomeRequestCategory::spawn_alloc_requester_responser_pair(1);
        let (connectome, _) = ConnectomeRequestCategory::spawn_alloc_requester_responser_pair(1);
        let ((_, mut mapping_calls, mut rule_calls, ..), work) = create_old_calls_to(cortical_areas, mappings, rules, genome, connectome);
        let mut slow_calls = pin!(work.answer());
        block_on_thread(polled_beside(
            async {
                // The first is taken, and the second finds nobody
                for _ in 0..2 {
                    assert!(mapping_calls.request(ReadMappingListFeagiRequestMessage {}).await.is_err());
                    assert!(rule_calls.request(ReadInfoFeagiRequestMessage::new("projector".to_string())).await.is_err());
                }
            },
            slow_calls.as_mut(),
        ));
    }
}

#[cfg(test)]
mod one_declaration_per_path {
    use super::{ChannelBackend, DocumentedGroup};
    use crate::basis::feagi_message::feagi_message_description::FeagiMessagePathElementDescription as Element;
    use crate::feagi_interop::transport::rest::server::open_api_builder::OpenApiCategories;
    use crate::feagi_interop::transport::rest::server::server_basis::GroupRestRoutes;

    /// The first of the group would answer, and the list of calls would show its words only. The old calls are left out, as they
    /// stand before the genome manager's on the same paths
    #[test]
    fn no_path_is_declared_twice_with_one_method() {
        let mut seen = Vec::new();
        let mut category = <GroupRestRoutes<DocumentedGroup, ChannelBackend> as OpenApiCategories>::CATEGORIES;
        while let Some(current) = category {
            let mut route = current.routes;
            while let Some(node) = route {
                let path = node.route.path_elements.iter().map(|element| match element {
                    Element::Static(text) => text.to_string(),
                    Element::Configurable { name } | Element::Parameter { name, .. } => format!("{{{name}}}"),
                });
                let call = (node.route.method as u8, path.collect::<Vec<_>>().join("/"));
                assert!(!seen.contains(&call), "{} declares {} again", current.name, call.1);
                seen.push(call);
                route = node.next;
            }
            category = current.next;
        }
    }
}

#[cfg(test)]
mod start_error_tests {
    use super::*;
    use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use crate::test_ports::free_address;

    /// What a start says that can't have these addresses, with the detail it keeps
    fn refused(rest: SocketAddr, configure: impl FnOnce(&mut ZenohConfigurationBuilder)) -> (String, Option<String>) {
        let mut zenoh_configuration = ZenohConfigurationBuilder::new();
        configure(&mut zenoh_configuration);
        let frequency = TargetFrequency::new_from_frequency(INITIAL_BURST_FREQUENCY_HZ).unwrap();
        let builder = DesignerBrainServerWorkerBuilder {
            advertised_addresses: AdvertisedAddresses { rest_api: None, zenoh: None },
            rest_server_socket: rest,
            rest_web_page_access: WebPageAccess::default(),
            zenoh_configuration: zenoh_configuration.build().unwrap(),
            initial_genome: GenomeStorageLiteOrFull::Lite(GenomeBuilder::init_essentials_genome(frequency).export_as_storage_genome_lite()),
            run_seed: 0,
            auto_create_missing_cortical_areas: true,
            data_folder: None,
            built_in_genomes: Default::default(),
        };
        let error = builder.build_worker(&FeagiStdThreadSpawner, ()).err().expect("the start is refused");
        let mut details = String::new();
        let mut source = core::error::Error::source(&error);
        while let Some(detail) = source {
            details.push_str(&detail.to_string());
            source = detail.source();
        }
        assert!(!details.contains(".rs:"), "{details}");
        println!("{error}");
        (error.to_string(), Some(details))
    }

    fn in_use(address: SocketAddr, port_for: &str) -> String {
        format!("The brain server can't start, because another program already uses {address}, its address for {port_for}. Often that is another FEAGI, perhaps in the background. Close it, or choose another port.")
    }

    #[test]
    fn a_taken_port_is_named() {
        let (taken, free) = (free_address(), free_address());
        let _holder = std::net::TcpListener::bind(taken).unwrap();
        assert_eq!(refused(taken, |zenoh| zenoh.set_ws_server_bind(free)).0, in_use(taken, "apps"));
        assert_eq!(refused(free, |zenoh| zenoh.set_ws_server_bind(taken)).0, in_use(taken, "bodies"));
    }

    #[cfg(feature = "zenoh_udp")]
    #[test]
    fn a_taken_port_for_small_boards_is_named() {
        let (rest, bodies, boards) = (free_address(), free_address(), free_address());
        let _holder = std::net::UdpSocket::bind(boards).unwrap();
        let said = refused(rest, |zenoh| {
            zenoh.set_ws_server_bind(bodies);
            zenoh.set_udp_server_bind(boards);
        });
        assert_eq!(said.0, in_use(boards, "small boards"));
    }

    /// macOS refuses a port below 1024 on one address, though not on all of them
    #[cfg(target_os = "macos")]
    #[test]
    fn a_port_that_is_not_allowed_is_named() {
        let low: SocketAddr = "127.0.0.1:80".parse().unwrap();
        let expected = |port_for| format!("The brain server can't start, because this computer doesn't allow it to use 127.0.0.1:80, its address for {port_for}. Choose another port above 1023.");
        assert_eq!(refused(low, |zenoh| zenoh.set_ws_server_bind(free_address())).0, expected("apps"));
        assert_eq!(refused(free_address(), |zenoh| zenoh.set_ws_server_bind(low)).0, expected("bodies"));
    }

    #[test]
    fn an_address_of_another_computer_is_named() {
        let foreign: SocketAddr = "192.0.2.1:8000".parse().unwrap();
        let expected = |port_for| format!("The brain server can't start, because 192.0.2.1, its address for {port_for}, isn't an address of this computer. Use 127.0.0.1 for this computer only, or 0.0.0.0 to let other devices on a network you trust connect too.");
        assert_eq!(refused(foreign, |zenoh| zenoh.set_ws_server_bind(free_address())).0, expected("apps"));
        assert_eq!(refused(free_address(), |zenoh| zenoh.set_ws_server_bind(foreign)).0, expected("bodies"));
    }

    #[test]
    fn bodies_and_apps_need_two_addresses() {
        let address = free_address();
        let said = refused(address, |zenoh| zenoh.set_ws_server_bind(address)).0;
        assert_eq!(said, format!("The brain server can't start, because bodies and apps have the same address, {address}. Give one of them another port."));
    }
}
