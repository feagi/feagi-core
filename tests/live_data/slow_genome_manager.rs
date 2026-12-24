//! The worker for connected bodies, with the test in the place of the genome manager and the burst loop, so that answers can
//! come late or never

use super::*;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelBuilder, FeagiChannelTransmitter};
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::{create_neuron_io_channels, BurstLoopNeuronIo};
use feagi_core::runtimes::brain_server::peripheral_worker::{create_agent_question_channels, start_peripheral_worker, PeripheralWorker};
use feagi_genome::genome_worker::genome_server::unit_areas::{
    Stimuli, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasQuestion, UnitAreasQuestionKind, UnitAreasRequester,
};
use feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use feagi_interop::transport::zenoh::zenoh_worker_builder::ZenohStdWorker;

type Receiver<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Receiver;
type Transmitter<T> = <FeagiChannelAllocBuilder<T> as FeagiChannelBuilder<T>>::Transmitter;

pub(super) struct Stand {
    pub(super) address: SocketAddr,
    zenoh: ZenohStdWorker,
    peripherals: PeripheralWorker,
    questions: Receiver<UnitAreasQuestion>,
    pub(super) answers: Transmitter<UnitAreasAnswer<Fiq>>,
    pub(super) burst_loop: BurstLoopNeuronIo<Fiq>,
}

impl Stand {
    pub(super) fn start(question_slots: usize) -> Self {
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
            create_agent_question_channels().1,
            false,
        ))
        .unwrap();
        Self {
            address,
            zenoh,
            peripherals,
            questions: questions_receiver,
            answers,
            burst_loop,
        }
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

    pub(super) fn stop(mut self) {
        block_on_thread(self.peripherals.stop()).unwrap();
        self.peripherals.join().unwrap();
        block_on_thread(self.zenoh.stop()).unwrap();
        self.zenoh.join().unwrap();
    }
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
        number,
        kind,
        areas: Vec::new(),
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: 1000.0,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        stimuli: Stimuli::default(),
    };
    let mut agent = FeagiAgent::new(network(stand.address), id("robot"), &[count_motor()], SafeStop::LeftToController).unwrap();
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
            [AgentEvent::Connected, AgentEvent::Lost(LostReason::AreasChanged), AgentEvent::Connected]
        ),
        "{events:?}"
    );
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), asked[1].number);
    stand.stop();
}

/// The program drops the wait during an attempt while the genome manager is busy, on a runtime with one thread. Its
/// node stays, so only the next attempt says that the one before it was given up
#[test]
fn a_dropped_attempt_leaves_nothing_behind() {
    let stand = Stand::start(8);
    let address = stand.address;
    let program = std::thread::spawn(move || {
        let mut agent = FeagiAgent::new(network(address), id("impatient"), &[count_motor()], SafeStop::LeftToController).unwrap();
        agent.open_network().expect("the network");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime");
        runtime.block_on(async {
            for _ in 0..2 {
                let attempt = agent.next_event_async(LIMIT, tokio::time::sleep);
                assert!(tokio::time::timeout(Duration::from_millis(700), attempt).await.is_err());
            }
            let event = agent.next_event_async(LIMIT, tokio::time::sleep).await;
            // The brain releases what the agent had, checked below
            agent.disconnect_async().await;
            event
        })
    });
    let (mut asked, mut released) = (Vec::new(), Vec::new());
    while asked.len() < 3 || released.len() < 2 {
        let question = stand.next_question();
        match question.kind {
            UnitAreasQuestionKind::Find => asked.push(question.number),
            UnitAreasQuestionKind::Release => released.push(question.number),
            kind => panic!("{kind:?}"),
        }
    }
    assert_eq!(released, asked[..2]);
    let answer = UnitAreasAnswer {
        number: asked[2],
        kind: UnitAreasAnswerKind::Find,
        areas: Vec::new(),
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: 1000.0,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        stimuli: Stimuli::default(),
    };
    FeagiChannelTransmitter::try_send(&stand.answers, answer).ok().unwrap();
    let event = program.join().unwrap();
    assert!(matches!(event, AgentEvent::Connected), "{event:?}");
    assert_eq!(stand.next_of_kind(UnitAreasQuestionKind::Release), asked[2]);
    stand.stop();
}
