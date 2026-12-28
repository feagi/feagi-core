//! Connects bodies to the brain: registration, sensor frames in, motor frames out, and agent stimulation. Never waits on another.

use crate::feagi_agent_loop::registration::{AskedUnit, ChangesConfirmed};
use super::agent_numbers::{AgentNumbers, AgentNumbersResponder};
use super::agent_store::{AgentKey, AgentStore, StoredAgent};
use super::agent_unit::described_units;
use super::motor_repeats::{KeptMotors, Repeat, repeat_age};
use super::request_agents::{
    AgentFrameStats, AgentInputRequestCategory, AgentInputRequests, AgentInputResponses, AgentSummary, ReadAllCapabilitiesFeagiRequestMessage,
    ReadAllCapabilitiesFeagiRequestMessageResponse, ReadDeviceRegistrationsFeagiRequestMessageResponse, ReadListFeagiRequestMessageResponse,
    ReadSensorSnapshotLastFeagiRequestMessageResponse, RegisteredAgentsRequestCategory, RegisteredAgentsRequests, RegisteredAgentsResponses,
};
use super::waiting_input::{Frame, WaitingInput};
use core::num::NonZeroU32;
use core::ops::ControlFlow;
use core::time::Duration;
use crate::feagi_agent_loop::agent_loop::silence_of;
use crate::feagi_agent_loop::frames::{
    brain_area_bytes, is_newer, place_of, voxel_at, BrainHeader, BrainState, FrameWriter, AREA_HEADER_BYTES, BRAIN_HEADER_BYTES,
    max_data_age_ms, MAX_TIME_BETWEEN_BRAIN_FRAMES_MS, VOXEL_BYTES,
};
use crate::feagi_agent_loop::motor_units::{is_in_steps, moves};
use crate::feagi_agent_loop::keys::{agent_of_sensor_key, all_sensors_key, motor_key, registration_key, state_key};
use crate::feagi_agent_loop::registration::{
    FeagiAgentIdentifier,
    AcceptedRegistration, AgentRegistrationReply, AgentRegistrationRequest, RegisteredArea, RegistrationRefusal, SizeConflict, SizeConflicts, UnitSet,
    MAX_REGISTRATION_BYTES, MAX_VOXELS_OF_AGENT,
};
use crate::feagi_agent_loop::registry::{AgentArea, AgentRegistry, AreaDirection, RegisterError, RegisteredAgent, MAX_AGENTS};
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::observability::component;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::QuantizedElementBase;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{
    BurstLoopState, BurstOutput, BurstOutputChoice, NeuronSignal, PeripheralNeuronIo, WatchedArea,
};
use crate::feagi_genome::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, Unit, UnitArea, UnitAreaRole};
use crate::feagi_io_units::{AreaCoder, UnitCoder};
use crate::basis::feagi_warn;
use crate::feagi_genome::genome_worker::genome_server::change_hashes::PartHash;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{
    is_above_burst_rate, AskingAgent, Changes, FoundStimulatedArea, FoundUnitArea, SizeConflict as GenomeSizeConflict, Stimuli, UnitAreasAnswer,
    UnitAreasAnswerKind, UnitAreasError, UnitAreasQuestion, UnitAreasQuestionKind, UnitAreasRequester,
};
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use crate::feagi_interop::transport::zenoh::zenoh_std::zenoh_configuration_builder::transport::ZenohLinkTx;
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::{ZenohStdWorker, ZenohWorkerRequests};
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{
    ZenohIncomingQuery, ZenohNodeChange, ZenohReceiver, ZenohSample, ZenohSender, ZenohWorkerRequestError,
};
use crate::feagi_io_units::GivenName;
use crate::feagi_agent_loop::description::{Description, DescriptionRecord, ReadDescriptionError, UnitDescription, UnreadablePart};
use std::collections::{HashMap, VecDeque};
use crate::feagi_io_units::agent_uuid::AgentUuidBytes;
use std::time::{Instant, SystemTime};

/// Of every voxel that fired in an area that only cares if one did
const STRENGTH: f32 = 1.0;

/// How many frames of all agents can wait for this worker. Newer ones are dropped when it is full
const SENSOR_FRAME_CAPACITY: usize = 256;
const REGISTRATION_CAPACITY: usize = 16;
const MAX_UNTOLD_CHANGES: usize = 256;
const NODE_CHANGE_CAPACITY: usize = 256;
/// Of each category of questions about the agents
const QUESTION_CAPACITY: usize = 4;

/// How long this worker sleeps when there is nothing to do. Bounds how late a frame is passed on
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The same while no agent is registered, when only a registration can come
const IDLE_POLL_INTERVAL_WITHOUT_AGENTS: Duration = Duration::from_millis(5);

/// How long the genome manager gets to find the areas of an agent. Must be shorter than an agent waits
const MAX_WAIT_FOR_AREAS: Duration = Duration::from_secs(3);
/// How long areas may take to change, on top of some bursts. So that one registration never keeps others waiting for ever
const MAX_WAIT_FOR_CHANGE: Duration = Duration::from_secs(120);

fn longest_change(time_between_bursts: Duration) -> Duration {
    MAX_WAIT_FOR_CHANGE.saturating_add(time_between_bursts.saturating_mul(10))
}

/// How long a registration may wait. A check needs the genome manager, and the end of the replaced session needs a burst
/// or two, so the slower the brain the longer it is
fn longest_wait(time_between_bursts: Duration) -> Duration {
    MAX_WAIT_FOR_AREAS.saturating_add(time_between_bursts.saturating_mul(3))
}

/// New input is passed on at most this many times between two bursts, so that the channel to the burst loop, which is
/// emptied once per burst, always has room
const MAX_INPUTS_PER_BURST: u32 = 32;

/// Where the clock of the frames starts. Close to the wrap, so that every run goes over it soon
const CLOCK_START_MS: u32 = u32::MAX - 10_000;

pub type PeripheralWorker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;

/// Where to find the neurons of an area of an agent
struct AreaLink<FIQ: FeagiIndexQuantization> {
    engine_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    layout: NeuronLayoutVoxel<FIQ>,
    is_held_for_a_burst: bool,
    /// If its values say what changed, which must add up and not replace each other
    is_change: bool,
    /// If its agent gets the charge every neuron fired with, and not only that it fired
    has_strengths: bool,
    /// What of a motor's values goes into later frames
    repeat: Repeat<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

impl<FIQ: FeagiIndexQuantization> AreaLink<FIQ> {
    fn signal_at(&self, size: [u32; 3], place: u32, potential: f32) -> Option<NeuronSignal<FIQ>> {
        let voxel = voxel_at(place, size)?.map(|axis| axis as usize);
        Some(NeuronSignal {
            neuron: self.layout.voxel_neuron_to_index(
                &CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(voxel),
                QuantizedElementBase::QUANT_ZERO,
            ),
            potential,
        })
    }

    fn place_of(&self, size: [u32; 3], neuron: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> Option<u32> {
        let coordinates = self.layout.get_neuron_layout_context(neuron).ok()?;
        let [x, y, z, _] = coordinates.as_slice().map(|axis| axis.quant_to_usize() as u32);
        place_of([x, y, z], size)
    }
}

/// If the burst loop stood still between two bursts. The worker's clock doesn't count a computer's sleep, the wall clock
/// does
fn stood_still(steady: Duration, wall: Option<Duration>, limit: Duration) -> bool {
    steady > limit || wall.is_some_and(|wall| wall > limit)
}

/// The Death area of an agent: it can fire once, so a burst whose areas aren't sent must not lose it
struct Death<FIQ: FeagiIndexQuantization> {
    session: NonZeroU32,
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// In the agent's frames
    number: u16,
    /// The burst it fired in last, or that of the frame that said it first
    fired_in: Option<u32>,
    /// When a frame with areas said that firing first. None while it was in no such frame
    said_at_ms: Option<u32>,
}

impl<FIQ: FeagiIndexQuantization> Death<FIQ> {
    /// The age and number that a frame with areas adds for the last firing. A firing of the frame's own burst is among the
    /// areas already. One that no frame with areas said yet is said as of this burst, and its repeats count from here.
    /// More than 255 bursts between data frames can't be repeated, as the age is a byte, as with motors
    fn said_again(&mut self, burst: u32, now_ms: u32, window_ms: u32) -> Option<(u8, u16)> {
        let fired_in = self.fired_in?;
        let Some(said_at_ms) = self.said_at_ms else {
            (self.fired_in, self.said_at_ms) = (Some(burst), Some(now_ms));
            return (fired_in != burst).then_some((0, self.number));
        };
        let age = repeat_age(fired_in, said_at_ms, burst, now_ms, window_ms)?;
        Some((age, self.number))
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

/// If a burst gives its output too late for values with this echo: they were older than allowed when it ran, as a
/// burst takes up what waits within one period
fn is_late_from_burst(now_ms: u32, echo_ms: u32, period_ms: u32) -> bool {
    now_ms.wrapping_sub(echo_ms) > max_data_age_ms(period_ms.saturating_mul(1000)).saturating_add(period_ms)
}

/// An input the burst loop was given
struct PassedOn {
    number: u32,
    /// The oldest time its values echoed. None if it has nothing with an age
    oldest_echo_ms: Option<u32>,
    frames: Vec<Frame>,
}

struct QueuedRegistration {
    query: ZenohIncomingQuery,
    request: AgentRegistrationRequest,
    description: Vec<u8>,
    unit_names: Vec<Option<GivenName>>,
    skipped_kinds: u32,
}

/// How far a registration is
#[derive(PartialEq, Eq)]
enum Phase {
    /// Asked, and nothing has changed
    Checking,
    /// Areas will change, and the burst loop still has to let go of what is replaced
    Ending,
    /// Asked to change them. The answer is waited for
    Applying,
}

/// A registration that waits for the genome manager
struct WaitingRegistration {
    phase: Phase,
    /// What the genome manager was asked
    question: UnitAreasQuestion,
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
pub(super) struct KeptRegistration(pub(super) Option<StoredAgent>, pub(super) Option<(AgentUuidBytes, Changed)>);

/// What the brain changed for an agent
#[derive(Default)]
pub(super) struct Changed {
    pub(super) motors: Vec<(Unit, u16)>,
    pub(super) sensors: Vec<(Unit, u16)>,
    pub(super) deleted_units: u8,
}

impl Changed {
    fn is_empty(&self) -> bool {
        self.motors.is_empty() && self.sensors.is_empty() && self.deleted_units == 0
    }
}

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
    /// Nodes of agents that are away, and since when. Each is kept for the lease
    away: Vec<(FeagiNodeID, Instant)>,
    lease: Duration,
    /// What agents registered, also those that left
    stored_agents: AgentStore,
    /// Whether an agent that registers gets the areas the genome lacks
    creates_missing_areas: bool,
    waiting_registrations: Vec<WaitingRegistration>,
    /// Read and not started yet. All are read at once, so that those of a node that left are dropped
    queued_registrations: VecDeque<QueuedRegistration>,
    /// Motor units the brain changed for an agent that didn't show yet that it got the reply which said so
    untold_changes: HashMap<AgentUuidBytes, Changed>,
    /// Of the agents with a motor rate
    motor_gates: Vec<MotorGate>,
    deaths: Vec<Death<FIQ>>,
    /// The sessions of registrations that ended, or never began, whose areas the genome manager still has to release
    ended_sessions: Vec<NonZeroU32>,

    /// What came since input was last passed on
    waiting_input: WaitingInput<FIQ>,
    /// The frames that input is made of
    waiting_frames: Vec<Frame>,
    outputs_changed: bool,
    /// `AreasChanged` was read, and the genome manager waits to hear so
    must_confirm_areas_changed: bool,
    /// If the burst loop was told to say what it used, and what fired
    is_watching: bool,
    /// A burst ran since a stimulus was passed on, but did not use it. A pause too short to be reported may have thrown it
    /// away. Any later input that is used says so
    must_ask_again: bool,
    last_input: u32,
    next_input_at: Instant,
    /// What is in which input, until a burst says it used that
    passed_on: VecDeque<PassedOn>,
    time_between_bursts: Duration,
    /// What the clock of the frames is counted from
    started: Instant,
    /// The bursts from now on whose motor values are not passed on, as they may come of old input
    stale_bursts: u8,
    /// When the last burst was said, by the worker's clock and by the wall clock
    last_burst_at: Option<(u32, SystemTime)>,
    /// After a standstill: motor values are also held back until this long after it was noticed
    held_after_standstill: Option<(u32, u32)>,
    /// The outputs since the standstill still follow each other at once: they waited for the worker, and don't count as
    /// bursts after it
    is_reading_waiting: bool,
    /// What the burst loop last said, for the frames in between
    last_burst: u32,
    last_state: BrainState,
    /// What motor channels fired last, to be repeated. Never anything that was held back
    kept_motors: KeptMotors<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    /// A person or a program asked for the bursts to stand still. Otherwise a pause is the brain's own
    is_held: bool,
    /// The burst loop said that it stands still since it was held
    held_was_paused: bool,
    next_short_frame_at: Instant,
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
        away: Vec::new(),
        lease: Duration::from_millis(ZenohLinkTx::default().lease),
        stored_agents: AgentStore::default(),
        waiting_registrations: Vec::new(),
        queued_registrations: VecDeque::new(),
        untold_changes: HashMap::new(),
        motor_gates: Vec::new(),
        deaths: Vec::new(),
        ended_sessions: Vec::new(),
        waiting_input: WaitingInput::default(),
        waiting_frames: Vec::new(),
        outputs_changed: false,
        must_confirm_areas_changed: false,
        is_watching: false,
        must_ask_again: false,
        last_input: 0,
        next_input_at: Instant::now(),
        passed_on: VecDeque::new(),
        time_between_bursts: Duration::ZERO,
        started: Instant::now(),
        stale_bursts: 0,
        last_burst_at: None,
        held_after_standstill: None,
        is_reading_waiting: false,
        last_burst: 0,
        last_state: BrainState::Running,
        kept_motors: KeptMotors::default(),
        is_held: false,
        held_was_paused: false,
        next_short_frame_at: Instant::now(),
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
        // Before more input is passed on, so that senders can't hold it off
        busy |= handler.ask_for_changes();
        busy |= handler.pass_input_on();
        busy |= handler.release_areas();
        busy |= handler.send_brain_frames();
        handler.send_short_frames();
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
    /// The time the frames carry
    fn now_ms(&self) -> u32 {
        // Cut off on purpose: the clock wraps around
        CLOCK_START_MS.wrapping_add(self.started.elapsed().as_millis() as u32)
    }

    fn follow_nodes(&mut self) -> bool {
        let mut busy = false;
        while let Ok(change) = self.node_changes.try_recv() {
            busy = true;
            let Some(ZenohNodeChange { node_id, is_there }) = change.into_inner() else { continue };
            // The same node back goes on with its session
            self.away.retain(|(away, _)| *away != node_id);
            if is_there {
                continue;
            }
            // It may have asked to register right before it left. Registered after this, it would stay for good
            self.read_registrations();
            self.queued_registrations.retain(|queued| queued.request.agent_node_id != node_id);
            let left_early = self
                .waiting_registrations
                .extract_if(.., |waiting| waiting.request.agent_node_id == node_id);
            self.ended_sessions.extend(left_early.map(|waiting| waiting.session));
            // Not removed yet, as a link that broke may come back
            if self.agents.agents().iter().any(|agent| agent.node_id() == node_id) {
                self.away.push((node_id, Instant::now()));
            }
        }
        while let Some(&(node_id, _)) = self.away.iter().find(|(_, since)| since.elapsed() >= self.lease) {
            self.remove_away(node_id);
            busy = true;
        }
        busy
    }

    fn remove_away(&mut self, node_id: FeagiNodeID) {
        self.away.retain(|(away, _)| *away != node_id);
        if let Some(agent) = self.agents.remove_node(node_id) {
            self.forget(&[agent]);
        }
    }

    fn is_away(&self, agent: &RegisteredAgent<AreaLink<FIQ>>) -> bool {
        self.away.iter().any(|(away, _)| *away == agent.node_id())
    }

    /// What is away gives way at once to a newcomer that needs its sensor or its place
    fn make_way(&mut self, request: &AgentRegistrationRequest, areas: &[AgentArea<AreaLink<FIQ>>]) {
        let is_replaced = |agent: &&RegisteredAgent<AreaLink<FIQ>>| agent.uuid() == request.agent_uuid || agent.node_id() == request.agent_node_id;
        let uses_one = |agent: &RegisteredAgent<AreaLink<FIQ>>| {
            let mut sensors = agent.areas().iter().filter(|used| used.direction == AreaDirection::Sensor);
            sensors.any(|used| areas.iter().any(|new| new.direction == AreaDirection::Sensor && new.link.engine_index == used.link.engine_index))
        };
        while let Some(node_id) = self.agents.agents().iter().find(|agent| self.is_away(agent) && uses_one(agent)).map(RegisteredAgent::node_id) {
            self.remove_away(node_id);
        }
        if self.agents.agents().iter().filter(|agent| !is_replaced(agent)).count() >= MAX_AGENTS {
            let away = self.agents.agents().iter().find(|agent| self.is_away(agent)).map(RegisteredAgent::node_id);
            if let Some(node_id) = away {
                self.remove_away(node_id);
            }
        }
    }

    /// Keeps what was registered over REST. Before the questions, so that they are answered with it
    async fn keep_registrations(&mut self) -> bool {
        let Some(keeper) = &self.questions.keeper else { return false };
        let (stored, agents) = (&mut self.stored_agents, &self.agents);
        let mut changed = None;
        let kept = keeper
            .try_process_next(async |KeptRegistration(agent, changes)| {
                changed = changes;
                if let Some(agent) = agent {
                    let connected = agents.agents();
                    stored.keep(agent, |key| connected.iter().any(|agent| key_of(agent) == *key));
                }
                Kept
            })
            .await
            .is_ok();
        if let Some((owner, changed)) = changed {
            self.keep_changes(owner, &changed);
        }
        kept
    }

    /// Answers what programs ask about the agents. An empty or closed channel just has nothing to answer
    async fn answer_questions(&self) -> bool {
        // One that is away may come back, but isn't connected
        let connected = || self.agents.agents().iter().filter(|agent| !self.is_away(agent));
        let stored = &self.stored_agents;
        let list = self.questions.registered_agents.try_process_next(async |request| match request {
            RegisteredAgentsRequests::ReadList(_) => RegisteredAgentsResponses::ReadList(Ok(ReadListFeagiRequestMessageResponse {
                agent_ids: connected().map(|agent| key_of(agent).as_str().to_owned()).collect(),
            })),
            RegisteredAgentsRequests::ReadAllCapabilities(asked) => {
                RegisteredAgentsResponses::ReadAllCapabilities(Ok(ReadAllCapabilitiesFeagiRequestMessageResponse {
                    agents: connected()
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
                    frame_stats: connected().filter(|agent| agent.frames_received() > 0).map(frame_stats).collect(),
                }))
            }
            AgentInputRequests::Nothing => AgentInputRequestCategory::not_implemented_response(&request),
        });
        let has_counted = count.await.is_ok();
        let mut has_numbered = false;
        if let Some(numbers) = &self.questions.numbers {
            let answer = async |_question| AgentNumbers {
                connected: u32::try_from(connected().count()).unwrap_or(u32::MAX),
                hash: agent_hash(connected, stored),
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
        self.deaths.retain(|death| !ended.contains(&death.session));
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
        if self.must_confirm_areas_changed {
            let question = UnitAreasQuestion { kind: UnitAreasQuestionKind::AreasChangedSeen, ..UnitAreasQuestion::default() };
            // Tried again if there is no room
            if self.unit_areas.questions.try_send(question).is_ok() {
                self.must_confirm_areas_changed = false;
                busy = true;
            }
        }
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
        let mut busy = self.read_registrations();
        busy |= self.start_registrations();
        busy
    }

    fn read_registrations(&mut self) -> bool {
        let mut busy = false;
        while let Ok(item) = self.registrations.try_recv() {
            busy = true;
            let Some(query) = item.into_inner() else { continue };
            let payload = query.payload();
            if let Some(confirmed) = ChangesConfirmed::read(&payload) {
                self.take_confirmation(&confirmed);
                let _ = query.reply(ChangesConfirmed::TAKEN.to_vec());
                continue;
            }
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
            // A node that asks again gave up what it asked before. An agent keeps its node, so nothing else ends that
            let node_id = request.agent_node_id;
            self.queued_registrations.retain(|queued| queued.request.agent_node_id != node_id);
            let given_up = self.waiting_registrations.extract_if(.., |waiting| waiting.request.agent_node_id == node_id);
            self.ended_sessions.extend(given_up.map(|waiting| waiting.session));
            if self.queued_registrations.len() >= REGISTRATION_CAPACITY {
                reply(&query, &AgentRegistrationReply::Refused(RegistrationRefusal::BrainNotReady));
                continue;
            }
            self.queued_registrations.push_back(QueuedRegistration { query, request, description, unit_names, skipped_kinds });
        }
        busy
    }

    fn start_registrations(&mut self) -> bool {
        let mut busy = false;
        // If areas are made, one at a time, so that none are made for an agent that one asked about at once then turns away
        while !self.creates_missing_areas || self.waiting_registrations.is_empty() {
            let Some(queued) = self.queued_registrations.pop_front() else { break };
            busy = true;
            let QueuedRegistration { query, request, description, unit_names, skipped_kinds } = queued;
            // Refused before anything is made for it
            let is_away = |node| self.away.iter().any(|(away, _)| *away == node);
            if self.agents.is_elsewhere(request.agent_uuid, request.agent_node_id, is_away) {
                reply(&query, &AgentRegistrationReply::Refused(RegistrationRefusal::AgentElsewhere));
                continue;
            }
            let is_replaced = |agent: &&RegisteredAgent<AreaLink<FIQ>>| agent.uuid() == request.agent_uuid || agent.node_id() == request.agent_node_id;
            // What is away stands in nobody's way
            let others = self.agents.agents().iter().filter(|agent| !is_replaced(agent) && !self.is_away(agent));
            if others.count() >= MAX_AGENTS {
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
            let session = new_session();
            // Ignored by the check: the replaced agents, and those whose release is on its way
            let replaced = self.agents.agents().iter().filter(is_replaced).map(|agent| agent.session());
            let ending = replaced.chain(self.ended_sessions.iter().copied()).map(NonZeroU32::get).collect();
            let changes = self.creates_missing_areas.then(|| Changes {
                motor_rate_hz: request.motor_rate_hz.map(f32::from),
                max_stimulated_voxels: u32::try_from(MAX_VOXELS_OF_AGENT).unwrap_or(u32::MAX).saturating_sub(unit_voxels),
                ending,
                is_ready: false,
            });
            let question = UnitAreasQuestion {
                number: session.get(),
                kind: UnitAreasQuestionKind::Find,
                units: request.units.to_vec(),
                unit_names,
                stimulated_areas: request.stimulated_areas.to_vec(),
                agent: Some(AskingAgent { uuid: request.agent_uuid, name: request.agent_id.as_ref().map(|id| id.as_str().to_owned()), changes }),
            };
            if self.unit_areas.questions.try_send(question.clone()).is_err() {
                reply(&query, &AgentRegistrationReply::Refused(RegistrationRefusal::BrainNotReady));
                continue;
            }
            self.waiting_registrations.push(WaitingRegistration {
                session,
                since: Instant::now(),
                phase: Phase::Checking,
                question,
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
                self.must_confirm_areas_changed = true;
                continue;
            }
            if matches!(answer.kind, UnitAreasAnswerKind::Held | UnitAreasAnswerKind::Released) {
                self.hold(answer.kind == UnitAreasAnswerKind::Held);
                continue;
            }
            if answer.kind == UnitAreasAnswerKind::Stimulate {
                self.stimulate_by_hand(&answer.stimuli);
                continue;
            }
            // Also when nobody waits for it any more: a slow brain's first answer says how long the next may take. Before
            // the first brain frame the answer is what says how fast the brain is
            if let Ok(period) = Duration::try_from_secs_f64(answer.bursts_per_second.recip()) {
                self.time_between_bursts = self.time_between_bursts.max(period);
            }
            if let Some(owner) = answer.owner {
                let motors = answer.changed_motors.clone();
                let changed = Changed { motors, sensors: answer.changed_sensors.clone(), deleted_units: answer.deleted_units };
                self.keep_changes(owner, &changed);
            }
            // None if it took too long, or the agent left. Its areas are released already
            let Some(index) = self
                .waiting_registrations
                .iter()
                .position(|waiting| waiting.session.get() == answer.number)
            else {
                continue;
            };
            if answer.is_change_needed {
                self.end_replaced(index);
                continue;
            }
            let WaitingRegistration {
                session,
                query,
                request,
                description,
                skipped_kinds,
                ..
            } = self.waiting_registrations.remove(index);
            let outcome = match answer.refused {
                // Nothing was noted as used, so there is nothing to release
                Some(error) => Err(refusal_of(error, &answer.size_conflicts, &request.units)),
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
        let longest_wait = longest_wait(self.time_between_bursts);
        let longest_change = longest_change(self.time_between_bursts);
        let too_late = self
            .waiting_registrations
            .extract_if(.., |waiting| {
                waiting.since.elapsed() >= if waiting.phase == Phase::Applying { longest_change } else { longest_wait }
            });
        for waiting in too_late {
            reply(&waiting.query, &AgentRegistrationReply::Refused(RegistrationRefusal::BrainNotReady));
            // The areas may be found later, or were found and the answer got lost. Released after either
            self.ended_sessions.push(waiting.session);
        }
        busy
    }

    /// Ends what the new registration replaces, as its areas are about to change
    fn end_replaced(&mut self, index: usize) {
        let waiting = &mut self.waiting_registrations[index];
        waiting.phase = Phase::Ending;
        waiting.since = Instant::now();
        let (uuid, node_id) = (waiting.request.agent_uuid, waiting.request.agent_node_id);
        let replaced = self.agents.remove_replaced(uuid, node_id);
        self.away.retain(|(away, _)| replaced.iter().all(|agent| agent.node_id() != *away));
        self.end_as_replaced(&replaced);
    }

    fn end_as_replaced(&mut self, replaced: &[RegisteredAgent<AreaLink<FIQ>>]) {
        for agent in replaced {
            self.send_last_frame(agent, BrainState::Replaced);
            let session = agent.session();
            self.waiting_input.forget_session(session);
            self.waiting_frames.retain(|(of_session, _)| *of_session != session);
        }
        self.forget(replaced);
        self.kept_motors.clear();
    }

    /// Asks for the change once the burst loop has let go of what was replaced: it was told what to watch, all of that
    /// was taken, and the areas are released
    fn ask_for_changes(&mut self) -> bool {
        if self.outputs_changed || !self.ended_sessions.is_empty() || !self.neuron_io.input.is_empty() {
            return false;
        }
        let Some(waiting) = self.waiting_registrations.iter_mut().find(|waiting| waiting.phase == Phase::Ending) else {
            return false;
        };
        let mut question = waiting.question.clone();
        if let Some(changes) = question.agent.as_mut().and_then(|agent| agent.changes.as_mut()) {
            changes.ending.clear();
            changes.is_ready = true;
        }
        // Tried again if there is no room
        if self.unit_areas.questions.try_send(question).is_err() {
            return false;
        }
        waiting.phase = Phase::Applying;
        waiting.since = Instant::now();
        true
    }

    /// The program was told, so it isn't told again
    fn take_confirmation(&mut self, confirmed: &ChangesConfirmed) {
        let Some(kept) = self.untold_changes.get_mut(&confirmed.agent_uuid) else { return };
        kept.motors.retain(|unit| !confirmed.motors.contains(unit));
        kept.sensors.retain(|unit| !confirmed.sensors.contains(unit));
        kept.deleted_units = kept.deleted_units.saturating_sub(confirmed.deleted_units);
        if kept.is_empty() {
            self.untold_changes.remove(&confirmed.agent_uuid);
        }
    }

    fn keep_changes(&mut self, owner: AgentUuidBytes, changed: &Changed) {
        if changed.is_empty() {
            return;
        }
        // Far more than can be connected. One that never shows that it heard is given up for a newer one
        if self.untold_changes.len() >= MAX_UNTOLD_CHANGES && !self.untold_changes.contains_key(&owner) {
            if let Some(other) = self.untold_changes.keys().next().copied() {
                self.untold_changes.remove(&other);
            }
        }
        let kept = self.untold_changes.entry(owner).or_default();
        for unit in &changed.motors {
            if !kept.motors.contains(unit) {
                kept.motors.push(*unit);
            }
        }
        for unit in &changed.sensors {
            if !kept.sensors.contains(unit) {
                kept.sensors.push(*unit);
            }
        }
        kept.deleted_units = kept.deleted_units.saturating_add(changed.deleted_units);
    }

    /// Agents hear of an asked for pause at once: a body must not go on until the next frame
    fn hold(&mut self, is_held: bool) {
        if is_held {
            // What waits is from before: a standstill of the brain's own is none of this pause
            self.send_brain_frames();
        }
        self.is_held = is_held;
        self.held_was_paused = false;
        if !is_held {
            // Not only from the next burst on, which a slow brain gives much later
            self.last_state = BrainState::Running;
            return;
        }
        self.kept_motors.clear();
        self.last_state = BrainState::Paused;
        let now_ms = self.now_ms();
        for agent in self.agents.agents_mut() {
            send_short_frame(&self.sender, self.node_id, agent, self.last_state, self.last_burst, self.time_between_bursts, now_ms);
        }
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
        self.kept_motors.clear();
        let ended = core::mem::take(&mut self.agents).into_agents();
        self.away.clear();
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
            groups: found_groups,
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
        let groups = if found_groups.len() == request.units.len() {
            found_groups.iter().copied().collect()
        } else {
            request.units.iter().map(|unit| unit.group()).collect()
        };
        let mut changed_motors = UnitSet::default();
        let mut changed_sensors = UnitSet::default();
        let mut deleted_units = 0;
        if let Some(changed) = self.untold_changes.get(&request.agent_uuid) {
            deleted_units = changed.deleted_units;
            for (place, unit) in (0u8..).zip(&request.units) {
                if changed.motors.contains(&(unit.unit(), unit.group())) {
                    changed_motors.insert(place);
                }
                if changed.sensors.contains(&(unit.unit(), unit.group())) {
                    changed_sensors.insert(place);
                }
            }
        }
        let death_link = death_signal.map(|area| AgentArea {
            direction: AreaDirection::Motor,
            ..stimulated_link(area)
        });
        let repeats: Vec<_> = found.iter().map(|area| repeat_of(&request.units, area, &found)).collect();
        let links = found
            .into_iter()
            .zip(repeats)
            .map(|(area, repeat)| AgentArea {
                direction: match area.unit_area.role() {
                    UnitAreaRole::Sensor { .. } => AreaDirection::Sensor,
                    UnitAreaRole::Motor { .. } => AreaDirection::Motor,
                },
                size: area.size,
                link: AreaLink {
                    engine_index: area.engine_index,
                    layout: area.layout,
                    is_held_for_a_burst: area.unit_area.hold_last_frame(),
                    is_change: area.unit_area.is_change(),
                    has_strengths: has_strengths(&area.unit_area),
                    repeat,
                },
            })
            .chain(stimulated_links)
            .chain(death_link)
            .collect::<Vec<_>>();
        // The last one, if there is a Death area
        let death = links.iter().enumerate().next_back().filter(|_| has_death_signal);
        let death = death.map(|(number, area)| (number as u16, area.link.engine_index));
        let kept = StoredAgent {
            key: AgentKey::of_uuid(request.agent_uuid),
            name: request.agent_id.as_ref().map(|name| name.as_str().to_owned()),
            units: request.units.to_vec(),
            description,
        };
        self.make_way(&request, &links);
        let is_away = |node| self.away.iter().any(|(away, _)| *away == node);
        let replaced = match self.agents.register(request.agent_uuid, request.agent_id, request.agent_node_id, session, links, is_away) {
            Ok(replaced) => replaced,
            Err(error) => {
                self.ended_sessions.push(session);
                return Err(match error {
                    RegisterError::TooManyAgents => RegistrationRefusal::TooManyAgents,
                    RegisterError::AgentElsewhere => RegistrationRefusal::AgentElsewhere,
                });
            }
        };
        self.end_as_replaced(&replaced);
        let agents = self.agents.agents();
        self.stored_agents.keep(kept, |key| agents.iter().any(|agent| key_of(agent) == *key));
        if let Some(rate) = request.motor_rate_hz {
            self.motor_gates.push(MotorGate {
                session,
                rate_hz: rate.into(),
                credit: 1.0,
            });
        }
        if let Some((number, area)) = death {
            self.deaths.push(Death { session, area, number, fired_in: None, said_at_ms: None });
        }
        Ok(AcceptedRegistration {
            units_apart: answer.units_apart,
            groups,
            changed_motors,
            changed_sensors,
            deleted_units,
            session,
            time_ms: self.now_ms(),
            areas,
            stimulated_areas,
            has_death_signal,
            skipped_kinds,
        })
    }

    /// The first sensor that another agent gives values to. One this registration replaces is not another
    fn find_sensor_in_use(&self, request: &AgentRegistrationRequest, found: &[FoundUnitArea<FIQ>]) -> Option<RegistrationRefusal> {
        let is_other = |agent: &&RegisteredAgent<AreaLink<FIQ>>| {
            agent.uuid() != request.agent_uuid && agent.node_id() != request.agent_node_id && !self.is_away(agent)
        };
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
        let now_ms = self.now_ms();
        let period_us = self.time_between_bursts.as_micros().try_into().unwrap_or(u32::MAX);
        while let Ok(item) = self.sensor_frames.try_recv_ref() {
            busy = true;
            let Some(sample) = &item.0 else { continue };
            let Some(node_id) = agent_of_sensor_key(&sample.key) else { continue };
            let waiting_input = &mut self.waiting_input;
            let received = self.agents.receive(node_id, now_ms, period_us, &sample.payload, |area, frame, header| {
                let link = &area.link;
                let signals = frame.voxels().filter_map(|(place, strength)| link.signal_at(area.size, place, strength));
                // Checked before this is called
                let Some(session) = NonZeroU32::new(header.session) else { return };
                let from = (session, header.sequence);
                match area.direction {
                    AreaDirection::Sensor if link.is_change => waiting_input.add_change(link.engine_index, from, header.echo_ms, signals),
                    AreaDirection::Sensor => waiting_input.set_sensor(link.engine_index, link.is_held_for_a_burst, from, header.echo_ms, signals),
                    AreaDirection::Stimulated => waiting_input.stimulate_from(link.engine_index, from, header.echo_ms, signals),
                    // Such a frame is refused
                    AreaDirection::Motor => {}
                }
            });
            // The agent hears about a refused frame with the next brain frame. Nobody is there to hear about one of an
            // agent that isn't registered
            let Ok((session, header)) = received else { continue };
            let sequence = header.sequence;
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
        let now_ms = CLOCK_START_MS.wrapping_add(self.started.elapsed().as_millis() as u32);
        let period_us = self.time_between_bursts.as_micros().try_into().unwrap_or(u32::MAX);
        let written = self.waiting_input.write_into(&mut input, now_ms, period_us);
        for (session, sequence) in written.too_old {
            // A newer frame of the agent that still waits can't count as used either, as that says all before it were
            let newer = self.waiting_frames.iter().position(|(of_session, _)| *of_session == session);
            let sequence = newer.map_or(sequence, |index| self.waiting_frames.swap_remove(index).1);
            self.agents.refuse_old(session, sequence);
        }
        for (session, sequence) in written.too_old_changes {
            forget_expired(&mut self.waiting_frames, session, sequence);
            self.agents.refuse_old(session, sequence);
        }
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
            if !frames.is_empty() || written.oldest_echo_ms.is_some() {
                self.passed_on.push_back(PassedOn {
                    number: self.last_input,
                    oldest_echo_ms: written.oldest_echo_ms,
                    frames,
                });
            }
        }
        true
    }

    //endregion

    fn send_brain_frames(&mut self) -> bool {
        let mut busy = false;
        while let Ok(output) = self.neuron_io.output.try_recv_ref() {
            busy = true;
            // The longer one, so that a change to a faster rate is no standstill
            let longest_period = self.time_between_bursts.max(output.time_between_bursts);
            self.time_between_bursts = output.time_between_bursts;
            let now_ms = CLOCK_START_MS.wrapping_add(self.started.elapsed().as_millis() as u32);
            let period_ms = u32::try_from(output.time_between_bursts.as_millis()).unwrap_or(u32::MAX);
            while let Some(passed) = self.passed_on.pop_front_if(|passed| !is_newer(passed.number, output.newest_input)) {
                // The burst loop stood still with it
                let is_late = passed.oldest_echo_ms.is_some_and(|echo| is_late_from_burst(now_ms, echo, period_ms));
                if is_late {
                    // A held area is used again in the next burst
                    self.stale_bursts = 2;
                }
                for (session, sequence) in passed.frames {
                    if is_late {
                        self.agents.refuse_old(session, sequence);
                    } else {
                        self.agents.mark_used(session, sequence);
                    }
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
            match output.state {
                // A release that got lost. Running before the loop stood still is from before the hold
                BurstLoopState::Running if self.held_was_paused => (self.is_held, self.held_was_paused) = (false, false),
                BurstLoopState::Running => {}
                BurstLoopState::Paused => self.held_was_paused |= self.is_held,
            }
            // A burst that was still computed when FEAGI was paused: no body may move after it said so
            let ran_past_pause = matches!(output.state, BurstLoopState::Running) && self.is_held && !self.held_was_paused;
            let state = match output.state {
                BurstLoopState::Running if ran_past_pause => BrainState::Paused,
                BurstLoopState::Running => BrainState::Running,
                BurstLoopState::Paused if self.is_held => BrainState::Paused,
                BurstLoopState::Paused => BrainState::Busy,
            };
            // Bursts whose output didn't get here may have ended what is kept
            if state == BrainState::Running && output.burst != self.last_burst.wrapping_add(1) {
                self.kept_motors.clear();
            }
            self.last_burst = output.burst;
            self.last_state = state;
            // What was on its way through the brain when it stood still comes out after it, as old as the standstill. A
            // pause that the burst loop says is none: what a person does in it has to be seen in the bursts after it
            let mut did_wait = false;
            if state == BrainState::Running {
                let limit = max_data_age_ms(longest_period.as_micros().try_into().unwrap_or(u32::MAX));
                let wall_now = SystemTime::now();
                let last = self.last_burst_at.replace((now_ms, wall_now));
                let gap = last.map(|(last_ms, _)| Duration::from_millis(now_ms.wrapping_sub(last_ms).into()));
                let stood = last.is_some_and(|(last_ms, last_wall)| {
                    // None if the wall clock was set back, which says nothing about a standstill
                    let wall = wall_now.duration_since(last_wall).ok();
                    stood_still(Duration::from_millis(now_ms.wrapping_sub(last_ms).into()), wall, Duration::from_millis(limit.into()))
                });
                if stood {
                    self.stale_bursts = 2;
                    // Outputs that already waited use up the two bursts at once, so it holds for two periods as well
                    let two_periods = u32::try_from(longest_period.saturating_mul(2).as_millis()).unwrap_or(u32::MAX);
                    self.held_after_standstill = Some((now_ms, two_periods));
                    self.is_reading_waiting = true;
                } else if self.is_reading_waiting {
                    // Only the first ones: later on, outputs that come close together are bursts all the same
                    self.is_reading_waiting = gap.is_some_and(|gap| gap < longest_period / 4);
                    if self.is_reading_waiting {
                        self.stale_bursts = 2;
                        did_wait = true;
                    }
                }
            } else {
                self.last_burst_at = None;
                self.held_after_standstill = None;
                self.is_reading_waiting = false;
            }
            self.held_after_standstill = self.held_after_standstill.filter(|(since, time)| now_ms.wrapping_sub(*since) < *time);
            let is_held_back = self.stale_bursts > 0 || self.held_after_standstill.is_some();
            let has_motor_values = !is_held_back && !ran_past_pause && state != BrainState::Busy;
            if !did_wait {
                self.stale_bursts = self.stale_bursts.saturating_sub(1);
            }
            // Before any agent's frame is left out. What is held back now must not come back later
            if state == BrainState::Running && has_motor_values && !self.is_held {
                keep_motors(&mut self.kept_motors, self.agents.agents(), &output, now_ms);
            } else {
                self.kept_motors.clear();
            }
            for agent in self.agents.agents_mut() {
                if state == BrainState::Busy {
                    agent.paused_by_itself();
                }
                let mut death = self.deaths.iter_mut().find(|death| death.session == agent.session());
                let has_death = death.is_some();
                if let Some(death) = &mut death {
                    if output.areas.iter().any(|fired| fired.area == death.area && fired.number_fired.quant_to_usize() > 0) {
                        (death.fired_in, death.said_at_ms) = (Some(output.burst), None);
                    }
                }
                // Only bursts are skipped. That the brain paused is always said
                if state == BrainState::Running {
                    let gate = self.motor_gates.iter_mut().find(|gate| gate.session == agent.session());
                    if gate.is_some_and(|gate| !gate.is_due(output.time_between_bursts)) {
                        // The agent still hears that a burst ran
                        send_short_frame(&self.sender, self.node_id, agent, state, output.burst, output.time_between_bursts, now_ms);
                        agent.burst_ran();
                        continue;
                    }
                }
                let header = BrainHeader {
                    state,
                    session: agent.session().get(),
                    burst: output.burst,
                    sensor_note: agent.sensor_note(),
                    refused: agent.take_refused(now_ms),
                    microseconds_between_bursts: output.time_between_bursts.as_micros().try_into().unwrap_or(u32::MAX),
                    has_motor_values,
                    time_ms: now_ms,
                };
                let has_areas = has_motor_values && state == BrainState::Running;
                let areas = if has_motor_values { agent.areas() } else { &[] };
                // Long enough for every loss that doesn't stop the body by itself
                let gate = self.motor_gates.iter().find(|gate| gate.session == agent.session());
                let interval = gate.map_or(0.0, |gate| gate.rate_hz.recip());
                let interval = Duration::try_from_secs_f64(interval).unwrap_or(Duration::MAX).max(output.time_between_bursts);
                let window = silence_of(header.microseconds_between_bursts).saturating_add(interval);
                let window_ms = u32::try_from(window.as_millis()).unwrap_or(u32::MAX);
                let death = death.filter(|_| has_areas).and_then(|death| death.said_again(output.burst, now_ms, window_ms));
                let frame = write_brain_frame(&mut self.frame_buffer, header, areas, &output, &self.kept_motors, window_ms, death);
                // Only fails once the network worker stopped
                // A Death is no motor command, and a program without motors hears of its bursts over every link
                let motor_areas = agent.areas().iter().filter(|area| area.direction == AreaDirection::Motor).count();
                let has_commands = has_motor_values && motor_areas > usize::from(has_death);
                let key_of = if has_commands { motor_key } else { state_key };
                let _ = self.sender.send(&key_of(self.node_id, agent.node_id()), frame.to_vec());
                if state == BrainState::Running {
                    agent.burst_ran();
                }
            }
        }
        busy
    }

    /// Every agent hears from the worker itself how late it is, also while no burst runs
    fn send_short_frames(&mut self) {
        let now = Instant::now();
        if now < self.next_short_frame_at {
            return;
        }
        self.next_short_frame_at = now + Duration::from_millis(u64::from(MAX_TIME_BETWEEN_BRAIN_FRAMES_MS));
        let now_ms = self.now_ms();
        for agent in self.agents.agents_mut() {
            send_short_frame(&self.sender, self.node_id, agent, self.last_state, self.last_burst, self.time_between_bursts, now_ms);
        }
    }

    fn send_last_frame(&self, agent: &RegisteredAgent<AreaLink<FIQ>>, state: BrainState) {
        let header = BrainHeader {
            state,
            session: agent.session().get(),
            burst: 0,
            sensor_note: agent.sensor_note(),
            refused: None,
            microseconds_between_bursts: 0,
            has_motor_values: false,
            time_ms: self.now_ms(),
        };
        let mut buffer = [0; BRAIN_HEADER_BYTES];
        let frame = FrameWriter::new_brain(&mut buffer, header).expect("the buffer fits a header").finish();
        let _ = self.sender.send(&state_key(self.node_id, agent.node_id()), frame.to_vec());
    }
}

/// A frame whose changes were dropped for their age can't count as used, unless a newer one of the agent waits, which
/// stands for it
fn forget_expired(waiting: &mut Vec<(NonZeroU32, u32)>, session: NonZeroU32, sequence: u32) {
    waiting.retain(|(of, newest)| *of != session || is_newer(*newest, sequence));
}

/// A brain frame without motor values: that the brain is there, at which burst it is, and what it refused for its age
fn send_short_frame<Link>(
    sender: &ZenohSender,
    brain: FeagiNodeID,
    agent: &mut RegisteredAgent<Link>,
    state: BrainState,
    burst: u32,
    time_between_bursts: Duration,
    now_ms: u32,
) {
    let header = BrainHeader {
        state,
        session: agent.session().get(),
        burst,
        sensor_note: agent.sensor_note(),
        refused: agent.report_too_old(now_ms),
        microseconds_between_bursts: time_between_bursts.as_micros().try_into().unwrap_or(u32::MAX),
        has_motor_values: false,
        time_ms: now_ms,
    };
    let mut buffer = [0; BRAIN_HEADER_BYTES];
    let frame = FrameWriter::new_brain(&mut buffer, header).expect("the buffer fits a header").finish();
    // Only fails once the network worker stopped
    let _ = sender.send(&state_key(brain, agent.node_id()), frame.to_vec());
}

fn stimulated_link<FIQ: FeagiIndexQuantization>(area: FoundStimulatedArea<FIQ>) -> AgentArea<AreaLink<FIQ>> {
    AgentArea {
        direction: AreaDirection::Stimulated,
        size: area.size,
        link: AreaLink {
            engine_index: area.engine_index,
            layout: area.layout,
            is_held_for_a_burst: false,
            is_change: false,
            has_strengths: false,
            repeat: Repeat::Never,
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

/// What of an area of a motor goes into later frames
fn repeat_of<FIQ: FeagiIndexQuantization>(
    units: &[CorticalUnitSpawnRequest],
    area: &FoundUnitArea<FIQ>,
    found: &[FoundUnitArea<FIQ>],
) -> Repeat<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>> {
    let UnitAreaRole::Motor { unit } = area.unit_area.role() else { return Repeat::Never };
    let checked = units.get(usize::from(area.unit)).and_then(|request| request.check().ok());
    let Some(checked) = checked.filter(|_| moves(unit)) else { return Repeat::Never };
    let number = area.unit_area.area();
    let Some(channel_width) = NonZeroU32::new(checked.channel_width(number)) else { return Repeat::Never };
    let Ok(coder) = checked.coder() else { return Repeat::Never };
    // A motor that is off when silent would start again
    let off_when_silent = match &coder {
        UnitCoder::Areas(areas) => match areas.get(number) {
            Some(AreaCoder::Percentage(layout)) => layout.zero_when_silent(),
            Some(AreaCoder::Boolean(_)) => true,
            _ => false,
        },
        _ => false,
    };
    if off_when_silent {
        Repeat::Never
    } else if !is_in_steps(area.unit_area.coding()) {
        Repeat::Values { channel_width }
    } else if matches!(coder, UnitCoder::Servo(_)) {
        // The positions of a servo are in the first of its areas
        let first = found.iter().find(|other| other.unit == area.unit && other.unit_area.area() == 0);
        first.map_or(Repeat::Never, |first| Repeat::Steps {
            channel_width,
            positions: first.engine_index,
        })
    } else {
        Repeat::Never
    }
}

/// Takes note of what the channels of all agents' motors fired in this burst
fn keep_motors<FIQ: FeagiIndexQuantization>(
    kept: &mut KeptMotors<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    agents: &[RegisteredAgent<AreaLink<FIQ>>],
    output: &BurstOutput<FIQ>,
    now_ms: u32,
) {
    kept.drop_old(output.burst);
    for (engine_index, fired, charges) in fired_areas(output) {
        let mut areas = agents.iter().flat_map(|agent| agent.areas());
        let area = areas.find(|area| area.direction == AreaDirection::Motor && area.link.engine_index == engine_index);
        let Some(area) = area else { continue };
        let strengths = charges.iter().copied().chain(core::iter::repeat(STRENGTH));
        for (neuron, strength) in fired.iter().zip(strengths) {
            let Some(place) = area.link.place_of(area.size, neuron) else { continue };
            let Some([x, ..]) = voxel_at(place, area.size) else { continue };
            match area.link.repeat {
                Repeat::Never => {}
                Repeat::Values { channel_width } => kept.keep(engine_index, x / channel_width, output.burst, now_ms, (place, strength)),
                Repeat::Steps { channel_width, positions } => kept.end_before(positions, x / channel_width, output.burst),
            }
        }
    }
}

/// The areas that fired in a burst, with their neurons and the charges of those that have them
#[allow(clippy::type_complexity)]
fn fired_areas<FIQ: FeagiIndexQuantization>(
    output: &BurstOutput<FIQ>,
) -> impl Iterator<
    Item = (
        EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        &[CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>],
        &[f32],
    ),
> {
    let mut fired = output.fired.as_slice();
    let mut charges = output.charges.as_slice();
    output.areas.iter().map(move |area| {
        let number_fired = area.number_fired.quant_to_usize();
        let (of_area, rest) = fired.split_at(number_fired);
        fired = rest;
        let (charges_of_area, rest) = charges.split_at(if area.has_charges { number_fired } else { 0 });
        charges = rest;
        (area.area, of_area, charges_of_area)
    })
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
fn agent_hash<'a, Link: 'a, There: Iterator<Item = &'a RegisteredAgent<Link>>>(there: impl Fn() -> There, stored: &AgentStore) -> u64 {
    let mut hash = PartHash::default();
    for (key, kept) in stored.hashes() {
        if there().any(|other| key_of(other) == *key) {
            hash.add(&kept);
        }
    }
    hash.finish()
}

/// The key an agent is listed and stored under
fn key_of<Link>(agent: &RegisteredAgent<Link>) -> AgentKey {
    AgentKey::of_uuid(agent.uuid())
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

/// The age, the area's number and the voxels of one channel
type Repeated<'a> = (u8, u16, &'a [(u32, f32)]);

/// Writes the motor areas of an agent that fired, after what channels fired in earlier bursts and the Death area of an
/// earlier burst. Those without any are left out
fn write_brain_frame<'a, FIQ: FeagiIndexQuantization>(
    buffer: &'a mut Vec<u8>,
    header: BrainHeader,
    areas: &[AgentArea<AreaLink<FIQ>>],
    output: &BurstOutput<FIQ>,
    kept: &KeptMotors<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    window_ms: u32,
    // The age and number of the Death area, if it has to be said again
    death: Option<(u8, u16)>,
) -> &'a [u8] {
    let number_voxels = |area: &AgentArea<AreaLink<FIQ>>| {
        output
            .areas
            .iter()
            .filter(|output| output.area == area.link.engine_index)
            .map(|output| output.number_fired.quant_to_usize())
            .sum::<usize>()
    };
    let motors = areas.iter().enumerate().filter(|(_, area)| area.direction == AreaDirection::Motor);
    let mut repeats: Vec<Repeated> = motors
        .flat_map(|(number, area)| {
            let channels = kept.repeats(area.link.engine_index, header.burst, header.time_ms, window_ms);
            channels.map(move |(age, voxels)| (age, number as u16, voxels))
        })
        .collect();
    // It has no voxels: that it is there says that it fired
    repeats.extend(death.map(|(age, number)| (age, number, [].as_slice())));
    // Oldest first, and the channels of an area that have the same age together
    repeats.sort_by_key(|(age, number, _)| (core::cmp::Reverse(*age), *number));
    let same = |one: &Repeated, other: &Repeated| (one.0, one.1) == (other.0, other.1);
    let repeated_bytes: usize = repeats
        .chunk_by(same)
        .map(|channels| {
            let voxels = channels.iter().map(|(_, _, voxels)| voxels.len()).sum::<usize>();
            brain_area_bytes(u32::try_from(voxels).expect("no more than the voxels of the area"), 1) as usize
        })
        .sum();
    let max_bytes = BRAIN_HEADER_BYTES
        + repeated_bytes
        + areas
            .iter()
            .map(|area| AREA_HEADER_BYTES + number_voxels(area) * VOXEL_BYTES)
            .sum::<usize>();
    if buffer.len() < max_bytes {
        buffer.resize(max_bytes, 0);
    }
    const FITS: &str = "the buffer fits all that fired for every area";
    let mut writer = FrameWriter::new_brain(buffer, header).expect(FITS);
    for channels in repeats.chunk_by(same) {
        let Some(&(age, number, _)) = channels.first() else { continue };
        writer.start_repeated_area(number, age).expect(FITS);
        for (place, strength) in channels.iter().flat_map(|(_, _, voxels)| voxels.iter()) {
            writer.write_voxel(*place, *strength).expect(FITS);
        }
    }
    for (engine_index, of_area, charges_of_area) in fired_areas(output) {
        if of_area.is_empty() {
            continue;
        }
        let of_agent = areas
            .iter()
            .enumerate()
            .filter(|(_, area)| area.direction == AreaDirection::Motor && area.link.engine_index == engine_index);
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

/// `units` are those of the request
pub(super) fn refusal_of(error: UnitAreasError, size_conflicts: &[GenomeSizeConflict], units: &[CorticalUnitSpawnRequest]) -> RegistrationRefusal {
    let kind = |unit| AskedUnit::at(units, unit);
    match error {
        UnitAreasError::NoBrain => RegistrationRefusal::BrainNotReady,
        UnitAreasError::UnitRefused { unit, reason } => RegistrationRefusal::UnitRefused { unit, kind: kind(unit), reason },
        UnitAreasError::UnitAskedTwice { unit } => RegistrationRefusal::UnitAskedTwice { unit },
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
        UnitAreasError::NotSupportedYet { unit, area } => RegistrationRefusal::NotSupportedYet { unit, area, kind: kind(unit) },
        UnitAreasError::StimulatedAreaMissing { place } => RegistrationRefusal::StimulatedAreaMissing { place },
        UnitAreasError::StimulatedAreaNotSupported { place } => RegistrationRefusal::StimulatedAreaNotSupported { place },
        UnitAreasError::NotCreated { unit, area, reason } => RegistrationRefusal::CreationRefused { unit, area, reason },
        UnitAreasError::MotorRateRefused => RegistrationRefusal::MotorRateRefused,
        UnitAreasError::TooManyVoxels => RegistrationRefusal::TooManyVoxels,
        UnitAreasError::PlaceTaken { unit } => RegistrationRefusal::PlaceTaken { unit, kind: kind(unit) },
        UnitAreasError::AreaInUse => RegistrationRefusal::AreaInUse,
        UnitAreasError::StimulatedAreaDeleted { place } => RegistrationRefusal::StimulatedAreaDeleted { place },
        UnitAreasError::ChangeRefused { reason } => RegistrationRefusal::ChangeRefused { reason },
        UnitAreasError::ChangedInPart => RegistrationRefusal::ChangedInPart,
        UnitAreasError::StaysPaused => RegistrationRefusal::BrainStaysPaused,
        UnitAreasError::AgentElsewhere => RegistrationRefusal::AgentElsewhere,
        UnitAreasError::NoFreeGroup { unit } => RegistrationRefusal::NoFreeGroup { unit, kind: kind(unit) },
        UnitAreasError::NoRoom { reason } => RegistrationRefusal::NoRoom { reason },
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_frame_with_dropped_changes_is_not_waited_for() {
        let [one, two] = [1, 2].map(|session| core::num::NonZeroU32::new(session).expect("not 0"));
        let mut waiting = vec![(one, 5), (two, 5)];
        super::forget_expired(&mut waiting, one, 4);
        assert_eq!(waiting, [(one, 5), (two, 5)]);
        super::forget_expired(&mut waiting, one, 5);
        assert_eq!(waiting, [(two, 5)]);
    }

    use super::*;

    #[test]
    fn a_registration_waits_longer_the_slower_the_brain_is() {
        assert_eq!(longest_wait(Duration::ZERO), MAX_WAIT_FOR_AREAS);
        // The replaced session ends with the next burst, which must be inside the wait
        for period in [Duration::from_secs(2), Duration::from_secs(60), Duration::from_secs(24 * 60 * 60)] {
            assert!(longest_wait(period) > period * 2);
        }
    }

    #[test]
    fn a_standstill_is_seen_by_either_clock_and_not_in_a_wall_clock_set_back() {
        let (short, long, limit) = (Duration::from_millis(33), Duration::from_secs(60), Duration::from_millis(450));
        assert!(!stood_still(short, Some(short), limit));
        assert!(stood_still(long, Some(long), limit));
        assert!(stood_still(short, Some(long), limit), "the computer slept");
        assert!(!stood_still(short, None, limit), "set back");
        assert!(stood_still(long, None, limit));
    }

    #[test]
    fn what_a_stalled_burst_loop_used_is_late_also_over_the_wrap_of_the_clock() {
        let echo = u32::MAX - 100;
        let in_time = echo.wrapping_add(max_data_age_ms(0) + 10);
        assert!(!is_late_from_burst(in_time, echo, 10));
        assert!(is_late_from_burst(in_time.wrapping_add(1), echo, 10));
    }

    #[test]
    fn a_death_said_late_is_repeated_from_when_it_was_first_said() {
        let fired_in_2 = || Death::<crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy> {
            session: NonZeroU32::MIN,
            area: EngineCorticalIndex::new(1),
            number: 3,
            fired_in: Some(2),
            said_at_ms: None,
        };
        // No frame with areas came for long after the firing
        let mut death = fired_in_2();
        assert_eq!(death.said_again(8, 5_000, 500), Some((0, 3)));
        assert_eq!(death.said_again(9, 5_500, 500), Some((1, 3)));
        assert_eq!(death.said_again(10, 5_501, 500), None);
        // 1000 Hz with a data frame every 200 bursts: counted from the firing, the next frame's age wouldn't fit a byte
        let mut death = fired_in_2();
        assert_eq!(death.said_again(202, 5_000, 650), Some((0, 3)));
        assert_eq!(death.said_again(402, 5_200, 650), Some((200, 3)));
    }
}
