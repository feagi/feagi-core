//! Connects bodies to the brain: registration, sensor frames in, motor frames out, and agent stimulation. Never waits on another.

use super::agent_numbers::{AgentNumbers, AgentNumbersResponder};
use super::agent_store::{AgentKey, AgentStore, StoredAgent};
use super::agent_unit::described_units;
use super::request_agents::{
    AgentFrameStats, AgentInputRequestCategory, AgentInputRequests, AgentInputResponses, AgentSummary, ReadAllCapabilitiesFeagiRequestMessage,
    ReadAllCapabilitiesFeagiRequestMessageResponse, ReadDeviceRegistrationsFeagiRequestMessageResponse, ReadListFeagiRequestMessageResponse,
    ReadSensorSnapshotLastFeagiRequestMessageResponse, RegisteredAgentsRequestCategory, RegisteredAgentsRequests, RegisteredAgentsResponses,
};
use super::waiting_input::WaitingInput;
use core::num::NonZeroU32;
use core::ops::ControlFlow;
use core::time::Duration;
use feagi_basis::feagi_id::feagi_id::FeagiID;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::quantization::quantizable::QuantizedElementBase;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use feagi_basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::{
    BurstLoopState, BurstOutput, BurstOutputArea, BurstOutputChoice, NeuronSignal, PeripheralNeuronIo, WatchedArea,
};
use feagi_basis::{feagi_info, feagi_warn};
use feagi_basis::observability::component;
use feagi_genome::basis::cortical_unit::{AreaCoding, Unit, UnitArea, UnitAreaRole};
use feagi_genome::genome_worker::genome_server::change_hashes::PartHash;
use feagi_genome::genome_worker::genome_server::unit_areas::{
    is_above_burst_rate, FoundStimulatedArea, FoundUnitArea, SizeConflict as GenomeSizeConflict, Stimuli, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasError, CreationLimits,
    UnitAreasQuestion, UnitAreasQuestionKind, UnitAreasRequester,
};
use feagi_interop::node::feagi_node_id::FeagiNodeID;
use feagi_interop::transport::zenoh::zenoh_worker_builder::{ZenohStdWorker, ZenohWorkerRequests};
use feagi_interop::transport::zenoh::zenoh_worker_requests::{
    ZenohIncomingQuery, ZenohNodeChange, ZenohReceiver, ZenohSample, ZenohSender, ZenohWorkerRequestError,
};
use feagi_io_units::GivenName;
use feagi_pns::description::{Description, DescriptionRecord, ReadDescriptionError, UnitDescription, UnreadablePart};
use feagi_pns::frames::{place_of, voxel_at, BrainHeader, BrainState, FrameWriter, AREA_HEADER_BYTES, BRAIN_HEADER_BYTES, VOXEL_BYTES};
use feagi_pns::keys::{agent_of_sensor_key, all_sensors_key, motor_key, registration_key};
use feagi_pns::registration::{
    AcceptedRegistration, AgentRegistrationReply, AgentRegistrationRequest, FeagiAgentIdentifier, RegisteredArea, RegistrationRefusal, SizeConflict, SizeConflicts,
    MAX_REGISTRATION_BYTES, MAX_VOXELS_OF_AGENT,
};
use feagi_pns::registry::{MAX_AGENTS, is_newer, AgentArea, AgentRegistry, AreaDirection, RegisteredAgent};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

/// Of every voxel that fired in an area that only cares if one did
const STRENGTH: f32 = 1.0;

/// How many frames of all agents can wait for this worker. Newer ones are dropped when it is full
const SENSOR_FRAME_CAPACITY: usize = 256;
const REGISTRATION_CAPACITY: usize = 16;
const NODE_CHANGE_CAPACITY: usize = 256;
/// Of each category of questions about the agents
const QUESTION_CAPACITY: usize = 4;

/// How long this worker sleeps when there is nothing to do. Bounds how late a frame is passed on
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The same while no agent is registered, when only a registration can come
const IDLE_POLL_INTERVAL_WITHOUT_AGENTS: Duration = Duration::from_millis(5);

/// How long the genome manager gets to find the areas of an agent. Must be shorter than an agent waits
const MAX_WAIT_FOR_AREAS: Duration = Duration::from_secs(3);

/// New input is passed on at most this many times between two bursts, so that the channel to the burst loop, which is
/// emptied once per burst, always has room
const MAX_INPUTS_PER_BURST: u32 = 32;

pub type PeripheralWorker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;

/// Where to find the neurons of an area of an agent
struct AreaLink<FIQ: FeagiIndexQuantization> {
    engine_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    layout: NeuronLayoutVoxel<FIQ>,
    is_held_for_a_burst: bool,
    /// If its agent gets the charge every neuron fired with, and not only that it fired
    has_strengths: bool,
}

impl<FIQ: FeagiIndexQuantization> AreaLink<FIQ> {
    fn signal_at(&self, size: [u32; 3], place: u32, potential: f32) -> Option<NeuronSignal<FIQ>> {
        let voxel = voxel_at(place, size)?.map(|axis| axis as usize);
        Some(NeuronSignal {
            neuron: self
                .layout
                .voxel_neuron_to_index(&CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(voxel), QuantizedElementBase::QUANT_ZERO),
            potential,
        })
    }

    fn place_of(&self, size: [u32; 3], neuron: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Option<u32> {
        let coordinates = self.layout.get_neuron_layout_context(neuron).ok()?;
        let [x, y, z, _] = coordinates.as_slice().map(|axis| axis.quant_to_usize() as u32);
        place_of([x, y, z], size)
    }
}

/// Spreads the brain frames of an agent that wants fewer than one per burst
struct MotorGate {
    session: NonZeroU32,
    /// Frames per second
    rate_hz: f64,
    /// A frame is due at 1. The first one is due at once
    credit: f64,
}

impl MotorGate {
    /// To be called once for every burst. Keeps the exact rate on average
    fn is_due(&mut self, time_between_bursts: Duration) -> bool {
        const ROUNDING: f64 = 1e-6;
        let is_due = self.credit >= 1.0 - ROUNDING;
        if is_due {
            self.credit = (self.credit - 1.0).max(0.0);
        }
        self.credit += (self.rate_hz * time_between_bursts.as_secs_f64()).min(1.0);
        is_due
    }
}

/// A registration that waits for the genome manager
struct WaitingRegistration {
    /// Of the registration, if it comes to one. The genome manager notes its areas under this number too
    session: NonZeroU32,
    since: Instant,
    query: ZenohIncomingQuery,
    request: AgentRegistrationRequest,
    /// What came after the request, checked
    description: Vec<u8>,
    skipped_kinds: u32,
}

/// How many registrations over REST can wait to be kept. One is asked for at a time
const KEEP_CAPACITY: usize = 1;

/// A registration over REST to keep
#[derive(Default)]
pub(super) struct KeptRegistration(pub(super) Option<StoredAgent>);

/// The registration can be read now
#[derive(Default)]
pub(super) struct Kept;

impl Recyclable for KeptRegistration {
    fn new_for_recycler() -> Self {
        Self::default()
    }
}

impl Recyclable for Kept {
    fn new_for_recycler() -> Self {
        Self
    }
}

/// Has a registration kept, and waits until it is
pub(super) type RegistrationKeeper = FeagiRequesterAlloc<KeptRegistration, Kept>;

/// Where the questions of programs about the agents come in
pub struct AgentQuestions {
    /// None: nothing is registered except over the network
    keeper: Option<FeagiResponderAlloc<KeptRegistration, Kept>>,
    registered_agents: FeagiCategoryResponder<RegisteredAgentsRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    agent_input: FeagiCategoryResponder<AgentInputRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    /// Asked by the health check
    numbers: Option<AgentNumbersResponder>,
}

impl AgentQuestions {
    pub(crate) fn with_agent_numbers(mut self, numbers: AgentNumbersResponder) -> Self {
        self.numbers = Some(numbers);
        self
    }
}

/// Asks about the agents. For the REST server
pub type AgentQuestionRequesters = (
    FeagiCategoryRequester<RegisteredAgentsRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    FeagiCategoryRequester<AgentInputRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
);

pub fn create_agent_question_channels() -> (AgentQuestionRequesters, AgentQuestions) {
    let (list_requester, registered_agents) = RegisteredAgentsRequestCategory::spawn_alloc_requester_responser_pair(QUESTION_CAPACITY);
    let (input_requester, agent_input) = AgentInputRequestCategory::spawn_alloc_requester_responser_pair(QUESTION_CAPACITY);
    (
        (list_requester, input_requester),
        AgentQuestions {
            keeper: None,
            registered_agents,
            agent_input,
            numbers: None,
        },
    )
}

impl AgentQuestions {
    /// For whoever takes registrations over REST
    pub(super) fn add_keeper(&mut self) -> RegistrationKeeper {
        let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(KEEP_CAPACITY);
        self.keeper = Some(responder);
        requester
    }
}

pub struct PeripheralWorkerHandler<FIQ: FeagiIndexQuantization> {
    node_id: FeagiNodeID,
    sender: ZenohSender,
    registrations: ZenohReceiver<ZenohIncomingQuery>,
    sensor_frames: ZenohReceiver<ZenohSample>,
    node_changes: ZenohReceiver<ZenohNodeChange>,
    neuron_io: PeripheralNeuronIo<FIQ>,
    unit_areas: UnitAreasRequester<FIQ>,
    questions: AgentQuestions,

    agents: AgentRegistry<AreaLink<FIQ>>,
    /// What agents registered, also those that left
    stored_agents: AgentStore,
    /// Whether an agent that registers gets the areas the genome lacks
    creates_missing_areas: bool,
    waiting_registrations: Vec<WaitingRegistration>,
    /// Of the agents with a motor rate
    motor_gates: Vec<MotorGate>,
    /// The sessions of registrations that ended, or never began, whose areas the genome manager still has to release
    ended_sessions: Vec<NonZeroU32>,

    /// What came since input was last passed on
    waiting_input: WaitingInput<FIQ>,
    /// The frames that input is made of
    waiting_frames: Vec<(NonZeroU32, u32)>,
    outputs_changed: bool,
    /// If the burst loop was told to say what it used, and what fired
    is_watching: bool,
    /// A burst ran since a stimulus was passed on, but did not use it. A pause too short to be reported may have thrown it
    /// away. Any later input that is used says so
    must_ask_again: bool,
    last_input: u32,
    next_input_at: Instant,
    /// Which frames are in which input, until a burst says it used that
    passed_on: VecDeque<(u32, Vec<(NonZeroU32, u32)>)>,
    time_between_bursts: Duration,
    frame_buffer: Vec<u8>,
}

/// Starts the worker. `zenoh` must run for longer than it
pub async fn start_peripheral_worker<FIQ: FeagiIndexQuantization>(
    spawner: &FeagiStdThreadSpawner,
    zenoh: &mut ZenohStdWorker,
    node_id: FeagiNodeID,
    neuron_io: PeripheralNeuronIo<FIQ>,
    unit_areas: UnitAreasRequester<FIQ>,
    questions: AgentQuestions,
    creates_missing_areas: bool,
) -> Result<PeripheralWorker, PeripheralWorkerStartError> {
    // Nodes first, so that an agent that registers and leaves at once is noticed
    let node_changes = zenoh.watch_nodes(NODE_CHANGE_CAPACITY).await?;
    let sensor_frames = zenoh
        .declare_subscriber(all_sensors_key(node_id).as_str().to_owned(), SENSOR_FRAME_CAPACITY)
        .await?;
    let registrations = zenoh
        .declare_queryable(registration_key(node_id).as_str().to_owned(), REGISTRATION_CAPACITY)
        .await?;
    let sender = zenoh.get_sender().await?;
    let handler = PeripheralWorkerHandler {
        node_id,
        sender,
        registrations,
        sensor_frames,
        node_changes,
        neuron_io,
        unit_areas,
        questions,
        creates_missing_areas,
        agents: AgentRegistry::default(),
        stored_agents: AgentStore::default(),
        waiting_registrations: Vec::new(),
        motor_gates: Vec::new(),
        ended_sessions: Vec::new(),
        waiting_input: WaitingInput::default(),
        waiting_frames: Vec::new(),
        outputs_changed: false,
        is_watching: false,
        must_ask_again: false,
        last_input: 0,
        next_input_at: Instant::now(),
        passed_on: VecDeque::new(),
        time_between_bursts: Duration::ZERO,
        frame_buffer: Vec::new(),
    };
    let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
    let handle = spawner.spawn_worker(move || run_peripheral_worker(responder, handler))?;
    Ok(FeagiWorker::new(requester, handle))
}

async fn run_peripheral_worker<FIQ: FeagiIndexQuantization>(
    responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    handler: PeripheralWorkerHandler<FIQ>,
) {
    let mut commands = FeagiWorkerCommandRouter::new(handler, responder);
    while let ControlFlow::Continue(mut busy) = commands.try_handle_next().await {
        let handler = commands.processor_mut();
        // Every step does all that waits for it, so none can hold up another for long
        busy |= handler.follow_nodes();
        busy |= handler.receive_registrations();
        busy |= handler.finish_registrations();
        busy |= handler.receive_sensor_frames();
        busy |= handler.pass_input_on();
        busy |= handler.release_areas();
        busy |= handler.send_brain_frames();
        busy |= handler.keep_registrations().await;
        busy |= handler.answer_questions().await;
        if !busy {
            std::thread::sleep(if handler.must_watch() {
                IDLE_POLL_INTERVAL
            } else {
                IDLE_POLL_INTERVAL_WITHOUT_AGENTS
            });
        }
    }
}

impl<FIQ: FeagiIndexQuantization> FeagiWorkerCommandProcessor for PeripheralWorkerHandler<FIQ> {
    type CustomRequest = ();
    type CustomResponse = ();

    async fn on_stop(&mut self) {
        for agent in self.agents.agents() {
            self.send_last_frame(agent, BrainState::Stopping);
        }
    }

    async fn on_custom(&mut self, _request: ()) {}
}

impl<FIQ: FeagiIndexQuantization> PeripheralWorkerHandler<FIQ> {
    fn follow_nodes(&mut self) -> bool {
        let mut busy = false;
        while let Ok(change) = self.node_changes.try_recv() {
            busy = true;
            let Some(ZenohNodeChange { node_id, is_there: false }) = change.into_inner() else {
                continue;
            };
            // It may have asked to register right before it left. Registered after this, it would stay for good
            self.receive_registrations();
            let left_early = self
                .waiting_registrations
                .extract_if(.., |waiting| waiting.request.agent_node_id == node_id);
            self.ended_sessions.extend(left_early.map(|waiting| waiting.session));
            if let Some(agent) = self.agents.remove_node(node_id) {
                self.forget(&[agent]);
            }
        }
        busy
    }

    /// Keeps what was registered over REST. Before the questions, so that they are answered with it
    async fn keep_registrations(&mut self) -> bool {
        let Some(keeper) = &self.questions.keeper else { return false };
        let (stored, agents) = (&mut self.stored_agents, &self.agents);
        keeper
            .try_process_next(async |KeptRegistration(agent)| {
                if let Some(agent) = agent {
                    let connected = agents.agents();
                    stored.keep(agent, |key| connected.iter().any(|agent| key_of(agent) == *key));
                }
                Kept
            })
            .await
            .is_ok()
    }

    /// Answers what programs ask about the agents. An empty or closed channel just has nothing to answer
    async fn answer_questions(&self) -> bool {
        let agents = self.agents.agents();
        let stored = &self.stored_agents;
        let list = self.questions.registered_agents.try_process_next(async |request| match request {
            RegisteredAgentsRequests::ReadList(_) => RegisteredAgentsResponses::ReadList(Ok(ReadListFeagiRequestMessageResponse {
                agent_ids: agents.iter().map(|agent| key_of(agent).as_str().to_owned()).collect(),
            })),
            RegisteredAgentsRequests::ReadAllCapabilities(asked) => {
                RegisteredAgentsResponses::ReadAllCapabilities(Ok(ReadAllCapabilitiesFeagiRequestMessageResponse {
                    agents: agents
                        .iter()
                        .filter_map(|agent| {
                            let key = key_of(agent);
                            let summary = summary_of(stored.find(key.as_str())?, &asked)?;
                            Some((key.as_str().to_owned(), summary))
                        })
                        .collect(),
                }))
            }
            RegisteredAgentsRequests::ReadDeviceRegistrations(asked) => {
                RegisteredAgentsResponses::ReadDeviceRegistrations(Ok(ReadDeviceRegistrationsFeagiRequestMessageResponse {
                    units: stored.find(&asked.agent_id).map(|agent| described_units(&agent.units, &agent.description)),
                    agent_id: asked.agent_id.clone(),
                }))
            }
            RegisteredAgentsRequests::Nothing => RegisteredAgentsRequestCategory::not_implemented_response(&request),
        });
        let has_listed = list.await.is_ok();
        let count = self.questions.agent_input.try_process_next(async |request| match request {
            AgentInputRequests::ReadSensorSnapshotLast(_) => {
                AgentInputResponses::ReadSensorSnapshotLast(Ok(ReadSensorSnapshotLastFeagiRequestMessageResponse {
                    frame_stats: agents.iter().filter(|agent| agent.frames_received() > 0).map(frame_stats).collect(),
                }))
            }
            AgentInputRequests::Nothing => AgentInputRequestCategory::not_implemented_response(&request),
        });
        let has_counted = count.await.is_ok();
        let mut has_numbered = false;
        if let Some(numbers) = &self.questions.numbers {
            let answer = async |_question| AgentNumbers {
                connected: u32::try_from(agents.len()).unwrap_or(u32::MAX),
                hash: agent_hash(agents, stored),
            };
            has_numbered = numbers.try_process_next(answer).await.is_ok();
        }
        has_numbered || has_counted || has_listed
    }

    /// Ends what the brain still does for agents that were removed
    fn forget(&mut self, removed: &[RegisteredAgent<AreaLink<FIQ>>]) {
        self.ended_sessions.extend(removed.iter().map(|agent| agent.session()));
        self.outputs_changed = true;
        let ended = &self.ended_sessions;
        self.motor_gates.retain(|gate| !ended.contains(&gate.session));
        // The area may be gone when this would be passed on
        let agents = self.agents.agents();
        self.waiting_input.keep_sensors(|sensor| {
            let mut used = agents.iter().flat_map(|agent| agent.areas());
            used.any(|area| area.direction == AreaDirection::Sensor && area.link.engine_index == *sensor)
        });
    }

    /// Stimuli are given even after their agent left, and the burst loop has to say when it used them
    fn must_watch(&self) -> bool {
        !self.agents.agents().is_empty() || self.waiting_input.has_stimuli()
    }

    /// Tells the genome manager which areas may be deleted and resized again
    fn release_areas(&mut self) -> bool {
        // Not before the burst loop was told to stop watching them
        if self.outputs_changed {
            return false;
        }
        let mut busy = false;
        while let Some(session) = self.ended_sessions.last() {
            let question = UnitAreasQuestion {
                number: session.get(),
                kind: UnitAreasQuestionKind::Release,
                ..UnitAreasQuestion::default()
            };
            if self.unit_areas.questions.try_send(question).is_err() {
                // Full. The rest stays for the next time
                break;
            }
            self.ended_sessions.pop();
            busy = true;
        }
        busy
    }

    //region Registration

    fn receive_registrations(&mut self) -> bool {
        let mut busy = false;
        // If areas are made, one at a time, so that none are made for an agent that one asked about at once then turns away
        while !self.creates_missing_areas || self.waiting_registrations.is_empty() {
            let Ok(item) = self.registrations.try_recv() else { break };
            busy = true;
            let Some(query) = item.into_inner() else { continue };
            let payload = query.payload();
            let read = AgentRegistrationRequest::read(&payload).and_then(|(request, rest)| {
                let description = Description::read(rest, payload.len() - rest.len(), &request.units);
                let read = description.map(|description| (unit_names(&request, &description), description.skipped_kinds()));
                let (unit_names, skipped_kinds) = read.map_err(|error| {
                    log_unread_description(request.agent_id.as_ref(), &error);
                    RegistrationRefusal::Description(error)
                })?;
                Ok((request, rest.to_vec(), unit_names, skipped_kinds))
            });
            let (request, description, unit_names, skipped_kinds) = match read {
                Ok(read) => read,
                Err(refusal) => {
                    reply(&query, &AgentRegistrationReply::Refused(refusal));
                    continue;
                }
            };
            let is_replaced =
                |agent: &&RegisteredAgent<AreaLink<FIQ>>| (request.agent_id.is_some() && agent.id() == request.agent_id.as_ref()) || agent.node_id() == request.agent_node_id;
            let others = self.agents.agents().iter().filter(|agent| !is_replaced(agent));
            let other_agents: Vec<u32> = others.map(|agent| agent.session().get()).collect();
            if other_agents.len() >= MAX_AGENTS {
                reply(&query, &AgentRegistrationReply::Refused(RegistrationRefusal::TooManyAgents));
                continue;
            }
            let unit_voxels: u32 = request
                .units
                .iter()
                .filter_map(|unit| unit.check().ok())
                .flat_map(|unit| unit.areas(0))
                .map(|area| area.size().iter().fold(1u32, |voxels, side| voxels.saturating_mul(*side)))
                .fold(0, u32::saturating_add);
            let creation = self.creates_missing_areas.then(|| CreationLimits {
                motor_rate_hz: request.motor_rate_hz.map(f32::from),
                max_stimulated_voxels: u32::try_from(MAX_VOXELS_OF_AGENT).unwrap_or(u32::MAX).saturating_sub(unit_voxels),
                other_agents,
            });
            let session = new_session();
            let question = UnitAreasQuestion {
                number: session.get(),
                kind: UnitAreasQuestionKind::Find,
                units: request.units.to_vec(),
                unit_names,
                stimulated_areas: request.stimulated_areas.to_vec(),
                creation,
            };
            if self.unit_areas.questions.try_send(question).is_err() {
                reply(&query, &AgentRegistrationReply::Refused(RegistrationRefusal::BrainNotReady));
                continue;
            }
            self.waiting_registrations.push(WaitingRegistration {
                session,
                since: Instant::now(),
                query,
                request,
                description,
                skipped_kinds,
            });
        }
        busy
    }

    fn finish_registrations(&mut self) -> bool {
        let mut busy = false;
        while let Ok(answer) = self.unit_areas.answers.try_recv() {
            busy = true;
            if answer.kind == UnitAreasAnswerKind::AreasChanged {
                self.end_all_registrations();
                continue;
            }
            if answer.kind == UnitAreasAnswerKind::Stimulate {
                self.stimulate_by_hand(&answer.stimuli);
                continue;
            }
            // None if it took too long, or the agent left. Its areas are released already
            let Some(index) = self
                .waiting_registrations
                .iter()
                .position(|waiting| waiting.session.get() == answer.number)
            else {
                continue;
            };
            let WaitingRegistration {
                session,
                query,
                request,
                description,
                skipped_kinds,
                ..
            } = self.waiting_registrations.remove(index);
            let outcome = match answer.refused {
                Some(error) => {
                    // Nothing was noted as used, so there is nothing to release
                    Err(match error {
                        UnitAreasError::SensorInUse { unit, area, agent } => {
                            let used_by = self.agents.agents().iter().find(|other| other.session().get() == agent);
                            // Gone in the meantime. It asks again
                            used_by.map_or(RegistrationRefusal::BrainNotReady, |other| RegistrationRefusal::SensorInUse {
                                unit,
                                area,
                                used_by: other.id().cloned(),
                            })
                        }
                        error => refusal_of(error, &answer.size_conflicts),
                    })
                }
                None => self.register(session, request, description, skipped_kinds, answer),
            };
            reply(
                &query,
                &match outcome {
                    Ok(accepted) => AgentRegistrationReply::Accepted(accepted),
                    Err(refusal) => AgentRegistrationReply::Refused(refusal),
                },
            );
        }
        let too_late = self
            .waiting_registrations
            .extract_if(.., |waiting| waiting.since.elapsed() >= MAX_WAIT_FOR_AREAS);
        for waiting in too_late {
            reply(&waiting.query, &AgentRegistrationReply::Refused(RegistrationRefusal::BrainNotReady));
            // The areas may be found later, or were found and the answer got lost. Released after either
            self.ended_sessions.push(waiting.session);
        }
        busy
    }

    fn stimulate_by_hand(&mut self, stimuli: &Stimuli<FIQ>) {
        let mut signals = stimuli.signals.as_slice();
        for area in &stimuli.areas {
            let (of_area, rest) = signals.split_at(usize::try_from(area.number_signals).expect("a length of a list of this host"));
            signals = rest;
            if area.is_forced {
                self.waiting_input.force(area.area, of_area);
            } else {
                self.waiting_input.stimulate(area.area, of_area.iter().copied());
            }
        }
    }

    /// The areas the agents know may be gone, or be others. Those that still fit are back as soon as their agents register again
    fn end_all_registrations(&mut self) {
        let ended = core::mem::take(&mut self.agents).into_agents();
        for agent in &ended {
            self.send_last_frame(agent, BrainState::AreasChanged);
        }
        self.waiting_input.forget_stimuli();
        self.waiting_input.forget_forced();
        self.forget(&ended);
    }

    #[allow(clippy::result_large_err)] // The refusal is sent as it is
    fn register(
        &mut self,
        session: NonZeroU32,
        request: AgentRegistrationRequest,
        description: Vec<u8>,
        skipped_kinds: u32,
        answer: UnitAreasAnswer<FIQ>,
    ) -> Result<AcceptedRegistration, RegistrationRefusal> {
        let UnitAreasAnswer {
            areas: found,
            stimulated_areas: stimulated,
            death_signal,
            bursts_per_second,
            created: made_places,
            ..
        } = answer;
        let is_too_fast = request.motor_rate_hz.is_some_and(|rate| is_above_burst_rate(rate, bursts_per_second));
        // The size of a stimulated area is only known now
        let sizes = found.iter().map(|area| area.size).chain(stimulated.iter().map(|area| area.size));
        let voxels = sizes.map(|size| size.iter().map(|side| u64::from(*side)).product::<u64>());
        let refusal = if is_too_fast {
            Some(RegistrationRefusal::MotorRateRefused)
        } else if voxels.sum::<u64>() > MAX_VOXELS_OF_AGENT {
            Some(RegistrationRefusal::TooManyVoxels)
        } else {
            self.find_sensor_in_use(&request, &found)
        };
        if let Some(refusal) = refusal {
            self.ended_sessions.push(session);
            return Err(refusal);
        }
        let areas = found
            .iter()
            .map(|area| RegisteredArea {
                unit: area.unit,
                area: area.unit_area.area(),
                size: area.size,
            })
            .collect::<heapless::Vec<_, _>>();
        let stimulated_areas = stimulated.iter().map(|area| area.size).collect::<heapless::Vec<_, _>>();
        let stimulated_links = stimulated.into_iter().map(stimulated_link);
        // Framed like a motor area. Its number comes after all others
        let has_death_signal = death_signal.is_some();
        let death_link = death_signal.map(|area| AgentArea {
            direction: AreaDirection::Motor,
            ..stimulated_link(area)
        });
        let links = found
            .into_iter()
            .map(|area| AgentArea {
                direction: match area.unit_area.role() {
                    UnitAreaRole::Sensor { .. } => AreaDirection::Sensor,
                    UnitAreaRole::Motor { .. } => AreaDirection::Motor,
                },
                size: area.size,
                link: AreaLink {
                    engine_index: area.engine_index,
                    layout: area.layout,
                    is_held_for_a_burst: area.unit_area.hold_last_frame(),
                    has_strengths: has_strengths(&area.unit_area),
                },
            })
            .chain(stimulated_links)
            .chain(death_link)
            .collect();
        let kept = StoredAgent {
            key: AgentKey::new(request.agent_id.as_ref(), request.agent_node_id),
            name: request.agent_id.as_ref().map(|name| name.as_str().to_owned()),
            units: request.units.to_vec(),
            description,
        };
        let kept_name = kept.name.clone();
        let Ok(replaced) = self.agents.register(request.agent_id, request.agent_node_id, session, links) else {
            self.ended_sessions.push(session);
            return Err(RegistrationRefusal::TooManyAgents);
        };
        for agent in &replaced {
            self.send_last_frame(agent, BrainState::Replaced);
        }
        self.forget(&replaced);
        let agents = self.agents.agents();
        self.stored_agents.keep(kept, |key| agents.iter().any(|agent| key_of(agent) == *key));
        if let Some(rate) = request.motor_rate_hz {
            self.motor_gates.push(MotorGate {
                session,
                rate_hz: rate.into(),
                credit: 1.0,
            });
        }
        let mut created = heapless::Vec::new();
        for (place, id) in made_places {
            if let Some(registered) = areas.get(usize::from(place)) {
                let RegisteredArea { unit, area, size } = registered;
                let id_text = id.to_base_64();
                let id_text = id_text.as_str();
                let name = &kept_name;
                feagi_info!(component::GENOME, "Made area {area} of unit {unit} with {size:?} voxels for agent {name:?}: {id_text}");
                // As long as the list of areas
                let _ = created.push((place, id.to_bytes()));
            }
        }
        Ok(AcceptedRegistration {
            created,
            session,
            areas,
            stimulated_areas,
            has_death_signal,
            skipped_kinds,
        })
    }

    /// The first sensor that another agent gives values to. One this registration replaces is not another
    fn find_sensor_in_use(&self, request: &AgentRegistrationRequest, found: &[FoundUnitArea<FIQ>]) -> Option<RegistrationRefusal> {
        let is_other = |agent: &&RegisteredAgent<AreaLink<FIQ>>| (request.agent_id.is_none() || agent.id() != request.agent_id.as_ref()) && agent.node_id() != request.agent_node_id;
        found
            .iter()
            .filter(|area| matches!(area.unit_area.role(), UnitAreaRole::Sensor { .. }))
            .find_map(|area| {
                let uses_it = |agent: &&RegisteredAgent<AreaLink<FIQ>>| {
                    let mut sensors = agent.areas().iter().filter(|used| used.direction == AreaDirection::Sensor);
                    sensors.any(|used| used.link.engine_index == area.engine_index)
                };
                let used_by = self.agents.agents().iter().filter(is_other).find(uses_it)?;
                Some(RegistrationRefusal::SensorInUse {
                    unit: area.unit,
                    area: area.unit_area.area(),
                    used_by: used_by.id().cloned(),
                })
            })
    }

    //endregion

    //region Input

    fn receive_sensor_frames(&mut self) -> bool {
        let mut busy = false;
        while let Ok(item) = self.sensor_frames.try_recv_ref() {
            busy = true;
            let Some(sample) = &item.0 else { continue };
            let Some(node_id) = agent_of_sensor_key(&sample.key) else { continue };
            let waiting_input = &mut self.waiting_input;
            let received = self.agents.receive(node_id, &sample.payload, |area, frame| {
                let link = &area.link;
                let signals = frame.voxels().filter_map(|(place, strength)| link.signal_at(area.size, place, strength));
                match area.direction {
                    AreaDirection::Sensor => waiting_input.set_sensor(link.engine_index, link.is_held_for_a_burst, signals),
                    AreaDirection::Stimulated => waiting_input.stimulate(link.engine_index, signals),
                    // Such a frame is refused
                    AreaDirection::Motor => {}
                }
            });
            // The agent hears about a refused frame with the next brain frame. Nobody is there to hear about one of an
            // agent that isn't registered
            let Ok((session, sequence)) = received else { continue };
            match self.waiting_frames.iter_mut().find(|(of_session, _)| *of_session == session) {
                Some((_, newest)) => *newest = sequence,
                None => self.waiting_frames.push((session, sequence)),
            }
        }
        busy
    }

    fn pass_input_on(&mut self) -> bool {
        let must_watch = self.must_watch();
        let outputs_changed = self.outputs_changed || must_watch != self.is_watching;
        if !outputs_changed && !self.must_ask_again && self.waiting_frames.is_empty() && !self.waiting_input.can_stimulate() {
            return false;
        }
        let now = Instant::now();
        if now < self.next_input_at {
            return false;
        }
        // If it is full, everything stays for the next time
        let Ok(mut input) = self.neuron_io.input.try_send_ref() else {
            return false;
        };
        self.next_input_at = now + self.time_between_bursts / MAX_INPUTS_PER_BURST;
        self.last_input = self.last_input.checked_add(1).unwrap_or(1);

        input.number = self.last_input;
        input.output = BurstOutputChoice::Unchanged;
        input.watched.clear();
        if outputs_changed {
            input.output = if must_watch {
                watch_motors(self.agents.agents(), &mut input.watched);
                BurstOutputChoice::Watched
            } else {
                BurstOutputChoice::Nothing
            };
            self.outputs_changed = false;
            self.is_watching = must_watch;
        }
        self.must_ask_again = false;
        input.areas.clear();
        input.signals.clear();
        self.waiting_input.write_into(&mut input);
        if self.agents.agents().is_empty() {
            // Nobody is left to hear about it
            self.passed_on.clear();
            self.waiting_frames.clear();
        } else {
            // A frame counts as used once all its sensors were
            let (agents, waiting_input) = (self.agents.agents(), &self.waiting_input);
            let is_complete = |(session, _): &mut (NonZeroU32, u32)| {
                let areas = agents.iter().filter(|agent| agent.session() == *session).flat_map(|agent| agent.areas());
                let mut sensors = areas.filter(|area| area.direction == AreaDirection::Sensor);
                !sensors.any(|area| waiting_input.is_sensor_waiting(&area.link.engine_index))
            };
            let frames = self.waiting_frames.extract_if(.., is_complete).collect::<Vec<_>>();
            if !frames.is_empty() {
                self.passed_on.push_back((self.last_input, frames));
            }
        }
        true
    }

    //endregion

    fn send_brain_frames(&mut self) -> bool {
        let mut busy = false;
        while let Ok(output) = self.neuron_io.output.try_recv_ref() {
            busy = true;
            self.time_between_bursts = output.time_between_bursts;
            while let Some((_, frames)) = self.passed_on.pop_front_if(|(number, _)| !is_newer(*number, output.newest_input)) {
                for (session, sequence) in frames {
                    self.agents.mark_used(session, sequence);
                }
            }
            self.waiting_input.mark_used(output.newest_input);
            match output.state {
                BurstLoopState::Running => self.must_ask_again = self.waiting_input.has_stimuli(),
                BurstLoopState::Paused => {
                    // Input is thrown away while paused, so no burst will ever say that it used it
                    self.passed_on.clear();
                    self.waiting_input.forget_stimuli();
                }
            }
            for agent in self.agents.agents_mut() {
                let state = match output.state {
                    BurstLoopState::Running => BrainState::Running,
                    BurstLoopState::Paused => BrainState::Paused,
                };
                // Only bursts are skipped. That the brain paused is always said
                if state == BrainState::Running {
                    let gate = self.motor_gates.iter_mut().find(|gate| gate.session == agent.session());
                    if gate.is_some_and(|gate| !gate.is_due(output.time_between_bursts)) {
                        continue;
                    }
                }
                let header = BrainHeader {
                    state,
                    session: agent.session().get(),
                    burst: output.burst,
                    newest_sensor_frame: agent.newest_used(),
                    refused: agent.take_refused(),
                    microseconds_between_bursts: output.time_between_bursts.as_micros().try_into().unwrap_or(u32::MAX),
                };
                let frame = write_brain_frame(&mut self.frame_buffer, header, agent.areas(), &output);
                // Only fails once the network worker stopped
                let _ = self.sender.send(&motor_key(self.node_id, agent.node_id()), frame.to_vec());
            }
        }
        busy
    }

    fn send_last_frame(&self, agent: &RegisteredAgent<AreaLink<FIQ>>, state: BrainState) {
        let header = BrainHeader {
            state,
            session: agent.session().get(),
            burst: 0,
            newest_sensor_frame: agent.newest_used(),
            refused: None,
            microseconds_between_bursts: 0,
        };
        let mut buffer = [0; BRAIN_HEADER_BYTES];
        let frame = FrameWriter::new_brain(&mut buffer, header).expect("the buffer fits a header").finish();
        let _ = self.sender.send(&motor_key(self.node_id, agent.node_id()), frame.to_vec());
    }
}

fn stimulated_link<FIQ: FeagiIndexQuantization>(area: FoundStimulatedArea<FIQ>) -> AgentArea<AreaLink<FIQ>> {
    AgentArea {
        direction: AreaDirection::Stimulated,
        size: area.size,
        link: AreaLink {
            engine_index: area.engine_index,
            layout: area.layout,
            is_held_for_a_burst: false,
            has_strengths: false,
        },
    }
}

/// If the values of an area of a motor are in the charge its neurons fire with. Of the others it is only which one fired
fn has_strengths(unit_area: &UnitArea) -> bool {
    match unit_area.role() {
        UnitAreaRole::Sensor { .. } => false,
        UnitAreaRole::Motor { .. } => match unit_area.coding() {
            AreaCoding::Boolean | AreaCoding::Percentage { .. } => false,
            AreaCoding::Picture { .. } | AreaCoding::Grid { .. } | AreaCoding::Pose { .. } => true,
        },
    }
}

/// The name of each unit, for the areas that are made
fn unit_names(request: &AgentRegistrationRequest, description: &Description<'_>) -> Vec<Option<GivenName>> {
    let mut names = vec![None; request.units.len()];
    for record in description.records() {
        if let DescriptionRecord::Unit(UnitDescription { unit, name: Some(name), .. }) = record {
            names[usize::from(unit)] = GivenName::new(name).ok();
        }
    }
    names
}

/// The text the agent gets doesn't say which part it is, as only a developer could use that
fn log_unread_description(agent: Option<&FeagiAgentIdentifier>, error: &ReadDescriptionError) {
    let agent = agent.map(FeagiAgentIdentifier::as_str);
    match error {
        ReadDescriptionError::Unreadable(UnreadablePart { kind, place, at }) => {
            feagi_warn!(component::GENOME, "Can't read the description of agent {agent:?}: kind {kind:?}, {place:?}, at byte {at} of the message");
        }
        ReadDescriptionError::NeedsNewerFeagi { kind } => {
            feagi_warn!(component::GENOME, "The description of agent {agent:?} has a part of the unknown kind {kind}, which can't be left out");
        }
        ReadDescriptionError::Refused(_) | ReadDescriptionError::TooLarge => {}
    }
}

/// Of the connected agents and what they registered. An agent that left counts no more, though its registration can still
/// be read
fn agent_hash<Link>(there: &[RegisteredAgent<Link>], stored: &AgentStore) -> u64 {
    let mut hash = PartHash::default();
    for (key, kept) in stored.hashes() {
        if there.iter().any(|other| key_of(other) == *key) {
            hash.add(&kept);
        }
    }
    hash.finish()
}

/// The key an agent is listed and stored under
fn key_of<Link>(agent: &RegisteredAgent<Link>) -> AgentKey {
    AgentKey::new(agent.id(), agent.node_id())
}

/// None if the question leaves this agent out
fn summary_of(agent: &StoredAgent, asked: &ReadAllCapabilitiesFeagiRequestMessage) -> Option<AgentSummary> {
    let has_sensors = agent.units.iter().any(|unit| matches!(unit.unit(), Unit::Sensor(_)));
    let has_motors = agent.units.iter().any(|unit| matches!(unit.unit(), Unit::Motor(_)));
    if asked.only.is_some_and(|only| !(only.sensors && has_sensors || only.motors && has_motors)) {
        return None;
    }
    Some(AgentSummary {
        agent_name: agent.name.clone(),
        has_sensors,
        has_motors,
        units: (asked.include_units == Some(true)).then(|| described_units(&agent.units, &agent.description)),
    })
}

/// Collects the motor areas of all agents, each once
fn watch_motors<FIQ: FeagiIndexQuantization>(agents: &[RegisteredAgent<AreaLink<FIQ>>], watched: &mut Vec<WatchedArea<FIQ>>) {
    let areas = agents.iter().flat_map(|agent| agent.areas());
    for area in areas.filter(|area| area.direction == AreaDirection::Motor) {
        if !watched.iter().any(|watched| watched.area == area.link.engine_index) {
            watched.push(WatchedArea {
                area: area.link.engine_index,
                with_charges: area.link.has_strengths,
            });
        }
    }
}

/// Writes the motor areas of an agent that fired. Those that didn't are left out
fn write_brain_frame<'a, FIQ: FeagiIndexQuantization>(
    buffer: &'a mut Vec<u8>,
    header: BrainHeader,
    areas: &[AgentArea<AreaLink<FIQ>>],
    output: &BurstOutput<FIQ>,
) -> &'a [u8] {
    let number_voxels = |area: &AgentArea<AreaLink<FIQ>>| {
        output
            .areas
            .iter()
            .filter(|output| output.area == area.link.engine_index)
            .map(|output| usize::try_from(output.number_fired).expect("a length of a list of this host"))
            .sum::<usize>()
    };
    let max_bytes = BRAIN_HEADER_BYTES
        + areas
            .iter()
            .map(|area| AREA_HEADER_BYTES + number_voxels(area) * VOXEL_BYTES)
            .sum::<usize>();
    if buffer.len() < max_bytes {
        buffer.resize(max_bytes, 0);
    }
    const FITS: &str = "the buffer fits all that fired for every area";
    let mut writer = FrameWriter::new_brain(buffer, header).expect(FITS);
    let mut fired = output.fired.as_slice();
    let mut charges = output.charges.as_slice();
    for BurstOutputArea {
        area: engine_index,
        number_fired,
        has_charges,
    } in &output.areas
    {
        let number_fired = usize::try_from(*number_fired).expect("a length of a list of this host");
        let (of_area, rest) = fired.split_at(number_fired);
        fired = rest;
        let (charges_of_area, rest) = charges.split_at(if *has_charges { number_fired } else { 0 });
        charges = rest;
        if of_area.is_empty() {
            continue;
        }
        let of_agent = areas
            .iter()
            .enumerate()
            .filter(|(_, area)| area.direction == AreaDirection::Motor && area.link.engine_index == *engine_index);
        for (number, area) in of_agent {
            writer.start_area(number as u16).expect(FITS);
            let strengths = charges_of_area.iter().copied().chain(core::iter::repeat(STRENGTH));
            for (neuron, strength) in of_area.iter().zip(strengths) {
                if let Some(place) = area.link.place_of(area.size, neuron) {
                    writer.write_voxel(place, strength).expect(FITS);
                }
            }
        }
    }
    writer.finish()
}

fn reply(query: &ZenohIncomingQuery, reply: &AgentRegistrationReply) {
    let mut buffer = [0; MAX_REGISTRATION_BYTES];
    let Ok(payload) = postcard::to_slice(reply, &mut buffer) else {
        debug_assert!(false, "no reply is longer than the buffer");
        return;
    };
    // The agent asks again if this doesn't reach it
    let _ = query.reply(payload.to_vec());
}

fn refusal_of(error: UnitAreasError, size_conflicts: &[GenomeSizeConflict]) -> RegistrationRefusal {
    match error {
        UnitAreasError::UnitRefused { unit } => RegistrationRefusal::UnitRefused { unit },
        UnitAreasError::AreaMissing { unit, area } => RegistrationRefusal::AreaMissing { unit, area },
        // A registration that was read has no more areas than the list holds
        UnitAreasError::SizeDiffers => RegistrationRefusal::SizeDiffers(SizeConflicts(
            size_conflicts
                .iter()
                .map(|conflict| SizeConflict {
                    unit: conflict.unit,
                    area: conflict.area,
                    cortical_id: conflict.cortical_id.to_bytes(),
                    asked: conflict.asked,
                    found: conflict.found,
                })
                .collect(),
        )),
        UnitAreasError::NotSupportedYet { unit, area } => RegistrationRefusal::NotSupportedYet { unit, area },
        UnitAreasError::StimulatedAreaMissing { place } => RegistrationRefusal::StimulatedAreaMissing { place },
        UnitAreasError::StimulatedAreaNotSupported { place } => RegistrationRefusal::StimulatedAreaNotSupported { place },
        UnitAreasError::NotCreated { unit, area, reason } => RegistrationRefusal::CreationRefused { unit, area, reason },
        UnitAreasError::MotorRateRefused => RegistrationRefusal::MotorRateRefused,
        UnitAreasError::TooManyVoxels => RegistrationRefusal::TooManyVoxels,
        // Turned into one with the name of the agent before
        UnitAreasError::SensorInUse { .. } => RegistrationRefusal::BrainNotReady,
    }
}

fn frame_stats<Link>(agent: &RegisteredAgent<Link>) -> AgentFrameStats {
    AgentFrameStats {
        source_id: agent.id().map(|name| name.as_str().to_owned()),
        frames_received: agent.frames_received(),
        sequential_frames_received: 0,
    }
}

/// Random, so that frames of an earlier run of the brain are told apart too
pub(super) fn new_session() -> NonZeroU32 {
    let [a, b, c, d, ..] = FeagiNodeID::new_random().into_id_bytes();
    NonZeroU32::new(u32::from_le_bytes([a, b, c, d])).unwrap_or(NonZeroU32::MIN)
}

#[derive(Debug, thiserror::Error)]
pub enum PeripheralWorkerStartError {
    #[error(transparent)]
    Zenoh(#[from] ZenohWorkerRequestError),
    #[error(transparent)]
    Spawn(#[from] FeagiWorkerSpawnError),
}
