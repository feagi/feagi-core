//! The worker for connected bodies, with the test in the place of the genome manager and the burst loop, so that answers can
//! come late or never

use super::*;
use crate::feagi_agent_loop::frames::{FrameWriter, SensorHeader};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_interop::node::agent_uuid::AGENT_UUID_TEXT_LENGTH;
use crate::runtimes::brain_server::request_agents::{ReadListFeagiRequestMessage, RegisteredAgentsRequestCategory};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::BurstLoopState;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelBuilder, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{create_neuron_io_channels, BurstLoopNeuronIo};
use crate::runtimes::brain_server::peripheral_worker::{create_agent_question_channels, start_peripheral_worker, PeripheralWorker};
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{
    FoundStimulatedArea, FoundUnitArea, Stimuli, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasError, UnitAreasQuestion, UnitAreasQuestionKind, UnitAreasRequester,
};
use crate::feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::ZenohStdWorker;

type Receiver<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Receiver;
type Transmitter<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Transmitter;

pub(super) struct Stand {
    pub(super) address: SocketAddr,
    zenoh: ZenohStdWorker,
    peripherals: PeripheralWorker,
    questions: Receiver<UnitAreasQuestion>,
    pub(super) answers: Transmitter<UnitAreasAnswer<Fiq>>,
    pub(super) burst_loop: BurstLoopNeuronIo<Fiq>,
    agent_list: FeagiCategoryRequester<RegisteredAgentsRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
}

impl Stand {
    pub(super) fn start(question_slots: usize) -> Self {
        Self::start_with(question_slots, false)
    }

    fn start_with(question_slots: usize, creates_missing_areas: bool) -> Self {
        let ((agent_list, _), agent_questions) = create_agent_question_channels();
        let address = free_address();
        let mut configuration = ZenohConfigurationBuilder::new();
        configuration.set_ws_server_bind(address);
        let mut roles = FeagiRoles::new();
        roles.set_role(FeagiRole::FeagiBrainEmbodimentEndpoint, true);
        let mut flags = FeagiNodeFlags::new();
        flags.set_roles(roles);
        let builder = ZenohWorkerBuilder::new(configuration.build().unwrap(), flags);
        let node_id = builder.feagi_node_id();
        let (mut zenoh, ()) = builder.build_worker(&FeagiStdThreadSpawner, None).unwrap();
        let (questions, questions_receiver) = FeagiChannelAllocBuilder::create_channels(question_slots);
        let (answers, answers_receiver) = FeagiChannelAllocBuilder::create_channels(4);
        let unit_areas = UnitAreasRequester {
            questions,
            answers: answers_receiver,
        };
        let (peripheral, burst_loop) = create_neuron_io_channels();
        let peripherals = block_on_thread(start_peripheral_worker::<Fiq>(
            &FeagiStdThreadSpawner,
            &mut zenoh,
            node_id,
            peripheral,
            unit_areas,
            agent_questions,
            creates_missing_areas,
        ))
        .unwrap();
        Self {
            address,
            zenoh,
            peripherals,
            questions: questions_receiver,
            answers,
            burst_loop,
            agent_list,
        }
    }

    fn connected(&mut self) -> Vec<String> {
        let list = block_on_thread(self.agent_list.request(ReadListFeagiRequestMessage {}));
        list.expect("answered").expect("a list").agent_ids
    }

    fn next_question(&self) -> UnitAreasQuestion {
        let start = Instant::now();
        loop {
            if let Ok(question) = FeagiChannelReceiver::try_recv(&self.questions) {
                return question;
            }
            assert!(start.elapsed() < LIMIT, "no question");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(super) fn next_of_kind(&self, kind: UnitAreasQuestionKind) -> u32 {
        let question = self.next_question();
        assert_eq!(question.kind, kind);
        question.number
    }

    /// Answers a registration with the areas of these units, one after the other in the engine
    pub(super) fn answer_with_areas(&self, units: &[CorticalUnitSpawnRequest], bursts_per_second: f64) {
        self.answer_with_death(units, bursts_per_second, None);
    }

    /// The same, with a Death area of one voxel at this place in the engine
    pub(super) fn answer_with_death(&self, units: &[CorticalUnitSpawnRequest], bursts_per_second: f64, death: Option<u32>) {
        let number = self.next_of_kind(UnitAreasQuestionKind::Find);
        self.answer_areas_with_death(number, units, bursts_per_second, death);
    }

    fn answer_areas(&self, number: u32, units: &[CorticalUnitSpawnRequest]) {
        self.answer_areas_with_death(number, units, BURSTS_PER_SECOND, None);
    }

    fn answer_areas_with_death(&self, number: u32, units: &[CorticalUnitSpawnRequest], bursts_per_second: f64, death: Option<u32>) {
        let asked = units.iter().enumerate().flat_map(|(unit, request)| {
            request.clone().check().expect("a unit").areas(0).map(move |area| (unit, area))
        });
        let areas = asked
            .enumerate()
            .map(|(index, (unit, area))| {
                let [x, y, z] = area.size().map(|side| side as usize);
                FoundUnitArea {
                    unit: unit as u8,
                    unit_area: area.unit_area(),
                    size: area.size(),
                    engine_index: EngineCorticalIndex::new(index as u32),
                    layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
                        DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, 1]),
                    ),
                }
            })
            .collect();
        let answer = UnitAreasAnswer {
            units_apart: Default::default(),
            changed_sensors: Default::default(),
            number,
            kind: UnitAreasAnswerKind::Find,
            areas,
            stimulated_areas: Vec::new(),
            death_signal: death.map(|engine_index| FoundStimulatedArea {
                size: [1, 1, 1],
                engine_index: EngineCorticalIndex::new(engine_index),
                layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
                    DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1, 1, 1, 1]),
                ),
            }),
            bursts_per_second,
            refused: None,
            size_conflicts: Vec::new(),
            created: Vec::new(),
            is_change_needed: false,
            groups: Vec::new(),
            owner: None,
            changed_motors: Vec::new(),
            deleted_units: 0,
            stimuli: Stimuli::default(),
        };
        FeagiChannelTransmitter::try_send(&self.answers, answer).ok().expect("room");
    }

    pub(super) fn stop(mut self) {
        block_on_thread(self.peripherals.stop()).unwrap();
        self.peripherals.join().unwrap();
        block_on_thread(self.zenoh.stop()).unwrap();
        self.zenoh.join().unwrap();
    }
}

/// An answer that has nothing but its number
fn bare_answer(number: u32) -> UnitAreasAnswer<Fiq> {
    UnitAreasAnswer {
        units_apart: Default::default(),
        changed_sensors: Default::default(),
        number,
        kind: UnitAreasAnswerKind::Find,
        areas: Vec::new(),
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: BURSTS_PER_SECOND,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        is_change_needed: false,
        groups: Vec::new(),
        owner: None,
        changed_motors: Vec::new(),
        deleted_units: 0,
        stimuli: Stimuli::default(),
    }
}

impl Stand {
    fn send_answer(&self, answer: UnitAreasAnswer<Fiq>) {
        FeagiChannelTransmitter::try_send(&self.answers, answer).ok().expect("room");
    }

    /// Answers the check that areas would change, and gives the number of the question that then asks for it
    fn let_areas_change(&mut self) -> u32 {
        let number = self.next_of_kind(UnitAreasQuestionKind::Find);
        self.send_answer(UnitAreasAnswer { is_change_needed: true, ..bare_answer(number) });
        let start = Instant::now();
        loop {
            // As the burst loop does. The area question follows once it has taken what it was told
            while self.burst_loop.input.try_recv_ref().is_ok() {}
            assert!(start.elapsed() < LIMIT, "areas never asked to change");
            // The release of a replaced session comes first
            let Ok(question) = FeagiChannelReceiver::try_recv(&self.questions) else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            if question.kind == UnitAreasQuestionKind::Find {
                let changes = question.agent.and_then(|agent| agent.changes).expect("may change areas");
                assert!(changes.is_ready && changes.ending.is_empty());
                return question.number;
            }
        }
    }

    /// Voxels of agents that reached the burst loop, once some did
    fn voxels_used(&mut self) -> usize {
        let (start, mut voxels) = (Instant::now(), 0);
        while voxels == 0 {
            assert!(start.elapsed() < LIMIT, "nothing reached the burst loop");
            while let Ok(input) = self.burst_loop.input.try_recv_ref() {
                voxels += input.signals.len();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        voxels
    }
}

/// Connected with the proximity sensor of the answer
fn connected_sensor(stand: &Stand, name: &'static str) -> Connection {
    let address = stand.address;
    let agent = std::thread::spawn(move || connection(address, name, &[proximity()]));
    stand.answer_with_areas(&[proximity()], BURSTS_PER_SECOND);
    agent.join().unwrap().expect("accepted")
}

#[test]
fn a_refused_change_leaves_the_old_session_as_it_was() {
    let mut stand = Stand::start_with(4, true);
    let mut agent = connected_sensor(&stand, "keeps");
    agent.begin_again(test_uuid("keeps"), &[servo()]);
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    let refused = Some(UnitAreasError::PlaceTaken { unit: 0 });
    stand.send_answer(UnitAreasAnswer { refused, ..bare_answer(number) });
    agent.send_sensor_frame(&sensor_frame(&agent, 1, 0, 0));
    assert_eq!(stand.voxels_used(), 1);
    assert_eq!(stand.connected(), [uuid_text("keeps")]);
    agent.close();
    stand.stop();
}

#[test]
fn what_is_sent_while_areas_change_reaches_no_area() {
    let mut stand = Stand::start_with(4, true);
    let mut agent = connected_sensor(&stand, "changes");
    agent.send_sensor_frame(&sensor_frame(&agent, 1, 0, 0));
    assert_eq!(stand.voxels_used(), 1);

    agent.begin_again(test_uuid("changes"), &[proximity()]);
    let number = stand.let_areas_change();
    assert!(stand.connected().is_empty(), "the old session has ended");
    agent.send_sensor_frame(&sensor_frame(&agent, 2, 0, 0));
    stand.answer_areas(number, &[proximity()]);
    agent.finish_again().expect("accepted");
    // The network keeps the order: had the old frame been used, its voxel would be there before this one's
    agent.send_sensor_frame(&sensor_frame(&agent, 3, 0, 0));
    assert_eq!(stand.voxels_used(), 1);
    agent.close();
    stand.stop();
}

/// The first answer of a slow brain can come too late, and still says how long the next one may take
#[test]
fn an_answer_nobody_waits_for_still_says_how_fast_the_brain_is() {
    let mut stand = Stand::start_with(4, true);
    let mut agent = connected_sensor(&stand, "slow");
    stand.send_answer(UnitAreasAnswer { bursts_per_second: 0.2, ..bare_answer(u32::MAX) });
    // Read behind the answer above
    let later = std::thread::spawn({
        let address = stand.address;
        move || connection(address, "later", &[count_motor()])
    });
    stand.answer_with_areas(&[count_motor()], BURSTS_PER_SECOND);
    let later = later.join().unwrap().expect("accepted");
    // Data this old is taken only by a brain that is known to be slow
    let mut buffer = [0; 64];
    let header = SensorHeader { session: agent.registration().session.get(), sequence: 1, echo_ms: time_now(&agent).wrapping_sub(5000) };
    let mut writer = FrameWriter::new_sensor(&mut buffer, header).unwrap();
    writer.start_area(0).unwrap();
    writer.write_voxel(0, 1.0).unwrap();
    agent.send_sensor_frame(writer.finish());
    assert_eq!(stand.voxels_used(), 1);
    agent.close();
    later.close();
    stand.stop();
}

/// The changed motors are told until the library confirms them. A data frame confirms nothing
#[test]
fn a_change_is_waited_for_and_told_until_heard() {
    let mut stand = Stand::start_with(4, true);
    let register = |address| std::thread::spawn(move || connection(address, "waits", &[proximity(), count_motor()]));

    let agent = register(stand.address);
    let number = stand.let_areas_change();
    let changed_motors = vec![(count_motor().unit(), count_motor().group())];
    let owner = Some(test_uuid("waits"));
    stand.send_answer(UnitAreasAnswer { owner, changed_motors, ..bare_answer(number) });
    let first = agent.join().unwrap().expect("accepted");
    assert!(first.registration().changed_motors.contains(1));
    first.close();
    stand.next_of_kind(UnitAreasQuestionKind::Release);

    // As if the reply had got lost: nothing was sent in that session
    let agent = register(stand.address);
    stand.answer_with_areas(&[proximity(), count_motor()], BURSTS_PER_SECOND);
    let second = agent.join().unwrap().expect("accepted");
    assert!(second.registration().changed_motors.contains(1));
    second.send_sensor_frame(&sensor_frame(&second, 1, 0, 0));
    assert_eq!(stand.voxels_used(), 1);
    second.close();
    stand.next_of_kind(UnitAreasQuestionKind::Release);

    let agent = register(stand.address);
    stand.answer_with_areas(&[proximity(), count_motor()], BURSTS_PER_SECOND);
    let third = agent.join().unwrap().expect("accepted");
    assert!(third.registration().changed_motors.contains(1));
    third.close();
    stand.stop();
}

/// Registers once on a thread of its own, as that waits for the reply
fn register(address: SocketAddr, name: &'static str) -> std::thread::JoinHandle<Result<(), ConnectionError>> {
    std::thread::spawn(move || connection(address, name, &[count_motor()]).map(Connection::close))
}

#[test]
fn an_answer_that_takes_too_long_is_released() {
    let stand = Stand::start(4);
    let agent = register(stand.address, "impatient");
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    assert!(matches!(
        agent.join().unwrap(),
        Err(ConnectionError::Refused(RegistrationRefusal::BrainNotReady))
    ));
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), number);
    stand.stop();
}

/// Its link breaks while the genome manager is busy. It must not be registered afterwards, as nobody would notice it leave
#[test]
fn an_agent_that_leaves_before_the_answer_is_released() {
    let stand = Stand::start(4);
    let relay = Relay::start(stand.address);
    let agent = register(relay.address, "in a hurry");
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    relay.cut();
    let start = Instant::now();
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), number);
    // Or it was only released because the answer took too long
    assert!(start.elapsed() < Duration::from_secs(2), "after {:?}", start.elapsed());
    assert!(agent.join().unwrap().is_err());
    stand.stop();
}

/// A registration that waits its turn goes with its node. Else the agent would be taken for connected until the next brain
#[test]
fn what_a_node_that_left_asked_is_not_registered() {
    let mut stand = Stand::start_with(4, true);
    let relay = Relay::start(stand.address);
    let at_relay = relay.address;
    let leaver = std::thread::spawn(move || connection(at_relay, "leaver", &[count_motor()]).unwrap());
    stand.answer_with_areas(&[count_motor()], BURSTS_PER_SECOND);
    let mut leaver = leaver.join().unwrap();

    let waiting = register(stand.address, "waiting");
    while FeagiChannelReceiver::is_empty(&stand.questions) {
        std::thread::sleep(Duration::from_millis(1));
    }
    // Waits its turn
    leaver.begin_again(test_uuid("leaver"), &[servo()]);
    // Read before the link breaks, or the test would pass without saying anything
    leaver.wait_until_read();
    relay.cut();
    let mut uuid = [0; AGENT_UUID_TEXT_LENGTH];
    let uuid = test_uuid("leaver").write_uuid_text(&mut uuid).to_owned();
    let start = Instant::now();
    while stand.connected().contains(&uuid) {
        assert!(start.elapsed() < LIMIT, "not noticed that it left");
        std::thread::sleep(Duration::from_millis(5));
    }
    stand.answer_with_areas(&[count_motor()], BURSTS_PER_SECOND);
    waiting.join().unwrap().unwrap();

    let later = std::thread::spawn({
        let address = stand.address;
        move || connection(address, "later", &[proximity()]).map(drop)
    });
    let next = loop {
        let question = stand.next_question();
        if question.kind == UnitAreasQuestionKind::Find {
            break question;
        }
    };
    assert_eq!(next.units, [proximity()], "asked for the node that left");
    stand.stop();
    assert!(later.join().unwrap().is_err());
}

/// The genome manager doesn't take questions for a while, so they don't fit into the channel
#[test]
fn no_release_is_lost_when_the_genome_manager_is_busy() {
    let stand = Stand::start(1);
    let relay = Relay::start(stand.address);
    let first = register(relay.address, "first");
    let released = stand.next_of_kind(UnitAreasQuestionKind::Find);
    // Fills the channel
    let second = register(stand.address, "second");
    while FeagiChannelReceiver::is_empty(&stand.questions) {
        std::thread::sleep(Duration::from_millis(1));
    }
    relay.cut();
    std::thread::sleep(Duration::from_millis(500));
    let second_number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), released);
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), second_number);
    assert!(first.join().unwrap().is_err() && second.join().unwrap().is_err());
    stand.stop();
}

/// As after a load that replaces the genome
#[test]
fn an_agent_registers_again_when_the_areas_changed() {
    let stand = Stand::start(4);
    let answer = |number, kind| UnitAreasAnswer {
        units_apart: Default::default(),
        changed_sensors: Default::default(),
        number,
        kind,
        areas: Vec::new(),
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: 1000.0,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        is_change_needed: false,
        groups: Vec::new(),
        owner: None,
        changed_motors: Vec::new(),
        deleted_units: 0,
        stimuli: Stimuli::default(),
    };
    let mut agent = FeagiAgent::new(network(stand.address), test_uuid("robot"), id("robot"), &[count_motor()], SafeStop::LeftToController).unwrap();
    let events = std::thread::spawn(move || {
        let events: Vec<AgentEvent> = (0..3).map(|_| agent.next_event(LIMIT)).collect();
        agent.disconnect();
        events
    });
    let first = stand.next_of_kind(UnitAreasQuestionKind::Find);
    FeagiChannelTransmitter::try_send(&stand.answers, answer(first, UnitAreasAnswerKind::Find))
        .ok()
        .unwrap();
    // Until it is there to hear about it
    std::thread::sleep(Duration::from_millis(500));
    FeagiChannelTransmitter::try_send(&stand.answers, answer(0, UnitAreasAnswerKind::AreasChanged))
        .ok()
        .unwrap();
    // The worker confirms that it ended the registrations, then releases them and asks again
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::AreasChangedSeen), 0);
    let mut asked = [stand.next_question(), stand.next_question()];
    asked.sort_by_key(|question| question.kind == UnitAreasQuestionKind::Find);
    assert_eq!((asked[0].kind, asked[0].number), (UnitAreasQuestionKind::Release, first));
    assert_eq!(asked[1].kind, UnitAreasQuestionKind::Find);
    FeagiChannelTransmitter::try_send(&stand.answers, answer(asked[1].number, UnitAreasAnswerKind::Find))
        .ok()
        .unwrap();
    let events = events.join().unwrap();
    assert!(
        matches!(
            events[..],
            [AgentEvent::Connected { .. }, AgentEvent::Lost(LostReason::AreasChanged), AgentEvent::Connected { .. }]
        ),
        "{events:?}"
    );
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), asked[1].number);
    stand.stop();
}

/// The program drops the wait during an attempt while the genome manager is busy, on a runtime with one thread. The next
/// call waits for the same reply, so the brain is asked once
#[test]
fn a_dropped_attempt_waits_for_the_same_reply() {
    let stand = Stand::start(8);
    let address = stand.address;
    let (seen, was_seen) = std::sync::mpsc::channel();
    let (dropped, was_dropped) = std::sync::mpsc::channel();
    let program = std::thread::spawn(move || {
        let mut agent = FeagiAgent::new(network(address), test_uuid("impatient"), id("impatient"), &[count_motor()], SafeStop::LeftToController).unwrap();
        agent.open_network().expect("the network");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime");
        runtime.block_on(async {
            // Dropped again and again until the brain has the question, and once more with the reply still open
            let mut is_seen = false;
            while !is_seen {
                is_seen = was_seen.try_recv().is_ok();
                let attempt = agent.next_event_async(LIMIT, tokio::time::sleep);
                assert!(tokio::time::timeout(Duration::from_millis(10), attempt).await.is_err());
            }
            dropped.send(()).unwrap();
            let event = agent.next_event_async(LIMIT, tokio::time::sleep).await;
            // The brain releases what the agent had, checked below
            agent.disconnect_async().await;
            event
        })
    });
    let asked = stand.next_of_kind(UnitAreasQuestionKind::Find);
    seen.send(()).unwrap();
    was_dropped.recv().expect("dropped attempts");
    let answer = UnitAreasAnswer {
        units_apart: Default::default(),
        changed_sensors: Default::default(),
        number: asked,
        kind: UnitAreasAnswerKind::Find,
        areas: Vec::new(),
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: 1000.0,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        is_change_needed: false,
        groups: Vec::new(),
        owner: None,
        changed_motors: Vec::new(),
        deleted_units: 0,
        stimuli: Stimuli::default(),
    };
    FeagiChannelTransmitter::try_send(&stand.answers, answer).ok().unwrap();
    let event = program.join().unwrap();
    assert!(matches!(event, AgentEvent::Connected { .. }), "{event:?}");
    // And not another question before this one
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), asked);
    stand.stop();
}

/// The burst loop throws input away while it pauses, and says that it paused only after 100 ms. So after a shorter pause
/// the next input counts the thrown one as used
#[test]
#[ignore = "A short pause loses input but reports it as used"]
fn a_value_thrown_away_in_a_short_pause_is_not_reported_as_used() {
    let mut stand = Stand::start(4);
    let (address, units) = (stand.address, [CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity))]);
    let (pause, paused) = std::sync::mpsc::channel();
    let asked = units.clone();
    let agent = std::thread::spawn(move || {
        let link = connection(address, "short pause", &asked).expect("registered");
        let first = sensor_frame(&link, 1, 0, 0);
        pause.send(()).expect("a burst loop");
        std::thread::sleep(Duration::from_millis(10));
        link.send_sensor_frame(&first);
        std::thread::sleep(Duration::from_millis(200));
        link.send_sensor_frame(&sensor_frame(&link, 2, 0, 0));
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            link.read_next(|header, _| header.sensor_note.used()).expect("open");
        }
        link.close();
    });
    stand.answer_with_areas(&units, 30.0);
    // A burst loop that pauses for 80 ms once
    let (mut burst, mut newest_input, mut pause_until, mut next_burst) = (0, 0, None, Instant::now());
    let (mut thrown, mut used) = (0, 0);
    while !agent.is_finished() {
        if paused.try_recv().is_ok() {
            pause_until = Some(Instant::now() + Duration::from_millis(80));
        }
        let is_paused = pause_until.is_some_and(|until| Instant::now() < until);
        while let Ok(input) = stand.burst_loop.input.try_recv_ref() {
            if is_paused {
                thrown += input.signals.len();
            } else {
                used += input.signals.len();
                newest_input = input.number;
            }
        }
        if !is_paused && Instant::now() >= next_burst {
            next_burst = Instant::now() + Duration::from_millis(33);
            burst += 1;
            if let Ok(mut output) = stand.burst_loop.output.try_send_ref() {
                output.state = BurstLoopState::Running;
                output.burst = burst;
                output.newest_input = newest_input;
                output.time_between_bursts = Duration::from_millis(33);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    agent.join().expect("the agent");
    stand.stop();
    // Both values reached FEAGI, and the program hears that both were used
    assert_eq!((thrown, used), (0, 2), "a value was thrown away and counted as used");
}

/// Which of ten bursts give motor values, when the burst loop stands still after the fifth for longer than data may be
/// old. What was on its way to the motors then comes out after it
fn motor_values_around_a_standstill(rate: u32) -> Vec<u32> {
    let mut stand = Stand::start(4);
    let (address, units) = (stand.address, [CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity)), servo()]);
    let asked = units.clone();
    let agent = std::thread::spawn(move || {
        let link = connection(address, "standstill", &asked).expect("registered");
        let (mut bursts, start) = (Vec::new(), Instant::now());
        while bursts.last().is_none_or(|burst| *burst < 10) && start.elapsed() < Duration::from_secs(30) {
            // Only frames with motor values come out of this
            match link.read_next(|header, _| header.burst).expect("open") {
                Some(burst) => bursts.push(burst),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        link.close();
        bursts
    });
    stand.answer_with_areas(&units, f64::from(rate));
    let period = Duration::from_secs(1) / rate;
    let limit = Duration::from_millis(u64::from(crate::feagi_agent_loop::frames::max_data_age_ms(period.as_micros() as u32)));
    // The connection has to be up before the first burst
    std::thread::sleep(Duration::from_millis(500));
    let (mut burst, mut next_burst) = (0, Instant::now());
    while !agent.is_finished() {
        while stand.burst_loop.input.try_recv_ref().is_ok() {}
        if Instant::now() >= next_burst && burst < 10 {
            burst += 1;
            // After the standstill a little further apart, so that burst 8 comes surely after two periods
            next_burst += match burst {
                5 => limit + Duration::from_millis(300),
                6.. => period + period / 8,
                _ => period,
            };
            if let Ok(mut output) = stand.burst_loop.output.try_send_ref() {
                output.state = BurstLoopState::Running;
                output.burst = burst;
                output.time_between_bursts = period;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let bursts = agent.join().expect("the agent");
    stand.stop();
    bursts
}

#[test]
fn motor_values_wait_two_bursts_after_a_standstill_and_not_between_the_bursts_of_a_slow_brain() {
    for rate in [30, 1] {
        assert_eq!(motor_values_around_a_standstill(rate), [1, 2, 3, 4, 5, 8, 9, 10], "at {rate} Hz");
    }
}

/// Outputs that waited when the worker stood still are read at once, and use up the two bursts. The two after them are
/// held all the same
fn motor_values_with_outputs_waiting(rate: u32, late: Duration) -> Vec<u32> {
    let mut stand = Stand::start(4);
    let (address, units) = (stand.address, [CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity)), servo()]);
    let asked = units.clone();
    let agent = std::thread::spawn(move || {
        let link = connection(address, "waiting", &asked).expect("registered");
        let (mut bursts, start) = (Vec::new(), Instant::now());
        while bursts.last().is_none_or(|burst| *burst < 9) && start.elapsed() < Duration::from_secs(30) {
            match link.read_next(|header, _| header.burst).expect("open") {
                Some(burst) => bursts.push(burst),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        link.close();
        bursts
    });
    stand.answer_with_areas(&units, f64::from(rate));
    std::thread::sleep(Duration::from_millis(500));
    let period = Duration::from_secs(1) / rate;
    let limit = Duration::from_millis(u64::from(crate::feagi_agent_loop::frames::max_data_age_ms(period.as_micros() as u32)));
    let mut send = |burst| {
        let mut output = stand.burst_loop.output.try_send_ref().expect("room");
        output.state = BurstLoopState::Running;
        output.burst = burst;
        output.time_between_bursts = period;
    };
    for burst in 1..=3 {
        send(burst);
        std::thread::sleep(period);
    }
    std::thread::sleep(limit + Duration::from_millis(300));
    send(4);
    send(5);
    // The bursts go on within a period of the ones that waited
    std::thread::sleep(period / 2);
    for burst in 6..=9 {
        send(burst);
        // Burst 7 comes this much later than the others, as on a slow computer
        std::thread::sleep(period + if burst == 6 { late } else { Duration::ZERO });
    }
    let bursts = agent.join().expect("the agent");
    stand.stop();
    bursts
}

#[test]
fn outputs_that_waited_do_not_use_up_the_hold() {
    for rate in [30, 1] {
        // Late by more than what is left of the two periods
        for late in [Duration::ZERO, Duration::from_secs(3) / (4 * rate)] {
            assert_eq!(motor_values_with_outputs_waiting(rate, late), [1, 2, 3, 8, 9], "at {rate} Hz, late by {late:?}");
        }
    }
}

/// Kept for the lease, but not through a brain load
#[test]
fn a_brain_load_ends_the_registration_of_an_agent_that_is_away() {
    let stand = Stand::start(4);
    let relay = Relay::start(stand.address);
    let address = relay.address;
    let agent = std::thread::spawn(move || connection(address, "away", &[count_motor()]).expect("registered"));
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    FeagiChannelTransmitter::try_send(&stand.answers, answer_without_areas(number, UnitAreasAnswerKind::Find)).ok().expect("room");
    let link = agent.join().expect("the agent");
    relay.cut();
    std::thread::sleep(Duration::from_secs(1));
    assert!(stand.questions.try_recv().is_err(), "kept");
    let start = Instant::now();
    FeagiChannelTransmitter::try_send(&stand.answers, answer_without_areas(0, UnitAreasAnswerKind::AreasChanged)).ok().expect("room");
    assert_eq!(stand.next_question().kind, UnitAreasQuestionKind::AreasChangedSeen);
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), number);
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    link.close();
    stand.stop();
}

fn answer_without_areas(number: u32, kind: UnitAreasAnswerKind) -> UnitAreasAnswer<Fiq> {
    UnitAreasAnswer {
        units_apart: Default::default(),
        changed_sensors: Default::default(),
        number,
        kind,
        areas: Vec::new(),
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: 30.0,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        is_change_needed: false,
        groups: Vec::new(),
        owner: None,
        changed_motors: Vec::new(),
        deleted_units: 0,
        stimuli: Stimuli::default(),
    }
}
