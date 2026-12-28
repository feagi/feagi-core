//! Agents give areas of any kind extra charge, as for a reward

use super::slow_genome_manager::Stand;
use super::*;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::first_to_last::ConnectivityRuleMapperFirstToLast;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInput, BurstLoopState, BurstOutput, BurstOutputChoice};
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::BrainRegionIDBuilder;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{
    FoundStimulatedArea, Stimuli, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasQuestionKind,
};

/// Longer than the effect of a stimulus lasts
const BURSTS_WATCHED: usize = 12;

const TIME_BETWEEN_BURSTS: Duration = Duration::from_millis(5);

pub(super) struct StimulatedBrain {
    pub(super) address: SocketAddr,
    pub(super) rest_address: SocketAddr,
    pub(super) worker: DesignerBrainServerWorker,
    pub(super) pain: CorticalIdBytes,
    pub(super) power: CorticalIdBytes,
    pub(super) memory: CorticalIdBytes,
    sensor: CorticalIdBytes,
}

pub(super) fn stimulated_layout(depth: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        1, 1, depth, 1,
    ]))
}

impl StimulatedBrain {
    /// The brain of the other tests, and Pain makes the last voxel of the servo fire
    pub(super) fn start() -> Self {
        let metadata = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
        let (mut builder, areas) = genome::connected_builder(BURSTS_PER_SECOND, &[proximity(), count_motor()], &[(0, 1)]);
        let (sensor, motor) = (areas[0], areas[1]);
        let root = *builder.get_root_region_id();
        let pain = CSTFoundationSignal::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(CoreSignal::Pain);
        let pain = builder
            .add_cortical_area_with_spawning_request(metadata("Pain"), Default::default(), root, pain)
            .unwrap();
        let power = CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(());
        let power = builder
            .add_cortical_area_with_spawning_request(metadata("Power"), Default::default(), root, power)
            .unwrap();
        // Not allowed in the root region
        let region = builder
            .add_brain_region(metadata("Inner"), Default::default(), root, BrainRegionIDBuilder::default())
            .unwrap();
        let memory = CSTProcessingMemory::new_default_spawning_request_for::<Fiq, NMFeagiLegacyMemoryQuantStandard32Bit>(());
        let memory = builder
            .add_cortical_area_with_spawning_request(metadata("Memory"), Default::default(), region, memory)
            .unwrap();
        let mapper = ConnectivityRuleMapperFirstToLast::init_generator(stimulated_layout(1), stimulated_layout(DEPTH as usize), ())
            .unwrap()
            .into_enum();
        let synapses = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(
                pain,
                motor,
                ConnectivityRuleIdentifier::FirstToLast,
                SMV2VMultiplierQuantEnum::Float32(synapses).into(),
                None,
                SynapticDelay::SHORTEST,
            )
            .unwrap();
        let (address, rest_address) = (free_address(), free_address());
        let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
        Self {
            address,
            rest_address,
            worker: start_brain_with_genome(address, rest_address, genome),
            pain: pain.to_bytes(),
            power: power.to_bytes(),
            memory: memory.to_bytes(),
            sensor: sensor.to_bytes(),
        }
    }
}

/// Sends one voxel to an area, by its number in the frames
fn send(connection: &Connection, sequence: u32, area: u16, place: u32, strength: f32) {
    send_at(connection, super::time_now(connection), sequence, area, place, strength);
}

/// With the echoed time given. [`send`] reads frames away to get a fresh one, which a test that counts every burst can't
fn send_at(connection: &Connection, echo_ms: u32, sequence: u32, area: u16, place: u32, strength: f32) {
    let mut buffer = [0; 64];
    let session = connection.registration().session.get();
    let mut writer = FrameWriter::new_sensor(&mut buffer, SensorHeader {
        session,
        sequence,
        echo_ms,
    }).unwrap();
    writer.start_area(area).unwrap();
    writer.write_voxel(place, strength).unwrap();
    connection.send_sensor_frame(writer.finish());
}

/// The burst, the newest frame used, and the voxels of the servo's target that fired
pub(super) type Seen = (u32, Option<u32>, Vec<u32>);

pub(super) fn next_seen(connection: &Connection) -> Seen {
    let start = Instant::now();
    loop {
        let seen = connection.read_next(|header, mut areas| {
            assert_eq!(header.refused, None);
            // Only the servo has motor areas, and nothing but its target is connected
            let fired = areas.next().map(|area| area.voxels().map(|(place, _)| place).collect());
            (header.burst, header.sensor_note.used(), fired.unwrap_or_default())
        });
        if let Some(seen) = seen.expect("the connection is open") {
            return seen;
        }
        assert!(start.elapsed() < LIMIT, "no burst");
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub(super) fn watch(connection: &Connection) -> Vec<Seen> {
    (0..BURSTS_WATCHED).map(|_| next_seen(connection)).collect()
}

#[test]
fn a_stimulus_is_given_in_one_burst_and_counts_as_input() {
    let brain = StimulatedBrain::start();
    let agent = stimulating_connection(brain.address, "rewards", &[count_motor()], &[brain.pain]).unwrap();
    let pain = agent.registration().number_of_stimulated_area(0).unwrap();
    assert_eq!(agent.registration().stimulated_areas[..], [[1, 1, 1]]);
    next_seen(&agent);
    for round in 0..5 {
        send(&agent, round * 2 + 1, pain, 0, 1.0);
        let seen = watch(&agent);
        let used = seen
            .iter()
            .find(|(_, newest, _)| *newest == Some(round * 2 + 1))
            .expect("the frame was used")
            .0;
        let fired: Vec<_> = seen.iter().filter(|(.., fired)| !fired.is_empty()).collect();
        assert_eq!(fired.len(), 1, "round {round}: {seen:?}");
        assert_eq!((fired[0].0, &fired[0].2[..]), (used.wrapping_add(DELAY), &[DEPTH - 1][..]));

        // Below the threshold, so it is no forced fire. The area keeps it, and the next round starts from there
        send(&agent, round * 2 + 2, pain, 0, 0.5);
        let seen = watch(&agent);
        assert!(seen.iter().any(|(_, newest, _)| *newest == Some(round * 2 + 2)));
        assert!(seen.iter().all(|(.., fired)| fired.is_empty()), "round {round}: {seen:?}");
    }
    agent.close();
    stop_brain(brain.worker);
}

#[test]
fn what_two_agents_give_the_same_area_adds_up() {
    let brain = StimulatedBrain::start();
    let watching = connection(brain.address, "watches", &[count_motor()]).unwrap();
    let agents = ["one", "two"].map(|name| stimulating_connection(brain.address, name, &[], &[brain.pain]).unwrap());
    for round in 1..=3 {
        next_seen(&watching);
        for agent in &agents {
            send(agent, round, 0, 0, 0.5);
        }
        let seen = watch(&watching);
        assert_eq!(seen.iter().filter(|(.., fired)| !fired.is_empty()).count(), 1, "round {round}: {seen:?}");
    }
    agents.into_iter().for_each(Connection::close);
    watching.close();
    stop_brain(brain.worker);
}

#[test]
fn a_sensor_can_be_stimulated_while_another_agent_feeds_it() {
    const FED: u32 = 3;
    const STIMULATED: u32 = 70;
    let brain = StimulatedBrain::start();
    let feeding = connection(brain.address, "feeds", &[proximity(), count_motor()]).unwrap();
    let stimulating = stimulating_connection(brain.address, "stimulates", &[], &[brain.sensor]).unwrap();
    let mut seen = Vec::new();
    for sequence in 1..=60 {
        // Read every round, so its newest time is fresh
        send_at(&feeding, feeding.brain_time_ms(), sequence, 0, FED, 1.0);
        if sequence == 20 {
            send(&stimulating, 1, 0, STIMULATED, 1.0);
        }
        seen.push(next_seen(&feeding));
    }
    let with = |place| seen.iter().filter(|(.., fired)| fired.contains(&place)).count();
    assert_eq!(with(STIMULATED), 1, "{seen:?}");
    println!("the sensor fired in {} of {} bursts", with(FED), seen.len());
    assert!(with(FED) > 45, "{seen:?}");
    feeding.close();
    stimulating.close();
    stop_brain(brain.worker);
}

#[test]
fn only_areas_that_take_input_can_be_stimulated() {
    let brain = StimulatedBrain::start();
    let refused = |stimulated: &[CorticalIdBytes]| match stimulating_connection(brain.address, "refused", &[], stimulated) {
        Err(ConnectionError::Refused(refusal)) => refusal,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted"),
    };
    assert_eq!(refused(&[]), RegistrationRefusal::NoUnits);
    assert_eq!(
        refused(&[brain.pain, *b"___hope_"]),
        RegistrationRefusal::StimulatedAreaMissing { place: 1 }
    );
    assert_eq!(refused(&[[0; 8]]), RegistrationRefusal::StimulatedAreaMissing { place: 0 });
    assert_eq!(refused(&[brain.power]), RegistrationRefusal::StimulatedAreaNotSupported { place: 0 });
    assert_eq!(
        refused(&[brain.pain, brain.memory]),
        RegistrationRefusal::StimulatedAreaNotSupported { place: 1 }
    );
    stop_brain(brain.worker);
}

//region With the test in place of the burst loop

/// Registers an agent that only stimulates one area of one neuron
fn stimulating_agent(stand: &Stand, name: String) -> Connection {
    let address = stand.address;
    let agent = std::thread::spawn(move || stimulating_connection(address, &name, &[], &[*b"___pain_"]).unwrap());
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    let answer = UnitAreasAnswer {
        units_apart: Default::default(),
        changed_sensors: Default::default(),
        number,
        kind: UnitAreasAnswerKind::Find,
        areas: Vec::new(),
        stimulated_areas: vec![FoundStimulatedArea {
            size: [1, 1, 1],
            engine_index: EngineCorticalIndex::quant_from_usize_unchecked(0),
            layout: stimulated_layout(1),
        }],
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
    agent.join().unwrap()
}

pub(super) fn next_input(stand: &Stand) -> Option<BurstInput<Fiq>> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(300) {
        if let Ok(input) = FeagiChannelReceiver::try_recv(&stand.burst_loop.input) {
            return Some(input);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn charge(input: &BurstInput<Fiq>) -> f32 {
    assert!(input.areas.iter().all(|area| !area.is_held_for_a_burst));
    input.signals.iter().map(|signal| signal.potential).sum()
}

fn next_charge(stand: &Stand) -> (u32, f32) {
    let start = Instant::now();
    loop {
        if let Some(input) = next_input(stand) {
            if charge(&input) > 0.0 {
                return (input.number, charge(&input));
            }
        }
        assert!(start.elapsed() < LIMIT, "the stimulus never came");
    }
}

fn report(stand: &Stand, state: BurstLoopState, newest_input: u32) {
    report_with_period(stand, state, newest_input, TIME_BETWEEN_BURSTS);
}

fn report_with_period(stand: &Stand, state: BurstLoopState, newest_input: u32, time_between_bursts: Duration) {
    let mut output = BurstOutput::new_for_recycler();
    output.state = state;
    output.newest_input = newest_input;
    output.time_between_bursts = time_between_bursts;
    FeagiChannelTransmitter::try_send(&stand.burst_loop.output, output).ok().unwrap();
}

/// The network may drop a frame, or the answer to it. So it is sent again until a burst used it, always with the same number,
/// of which the worker takes only the first
fn stimulate_until_used(agent: &Connection, sequence: u32) {
    const TIME_FOR_AN_ANSWER: Duration = Duration::from_millis(100);
    let start = Instant::now();
    while start.elapsed() < LIMIT {
        send(agent, sequence, 0, 0, 0.5);
        let sent_at = Instant::now();
        while sent_at.elapsed() < TIME_FOR_AN_ANSWER {
            match agent.read_next(|header, _| header.sensor_note.used()).expect("the connection is open") {
                Some(newest) if newest == Some(sequence) => return,
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
    panic!("stimulus {sequence} was never used");
}

#[test]
fn all_charge_of_many_agents_arrives_once() {
    const AGENTS: u32 = 8;
    const STIMULI_OF_AGENT: u32 = 50;
    const STIMULI: u32 = AGENTS * STIMULI_OF_AGENT;
    let stand = Stand::start(4);
    let agents: Vec<_> = (0..AGENTS).map(|number| stimulating_agent(&stand, format!("rewards {number}"))).collect();
    let sending: Vec<_> = agents
        .into_iter()
        .map(|agent| {
            std::thread::spawn(move || {
                (1..=STIMULI_OF_AGENT).for_each(|sequence| stimulate_until_used(&agent, sequence));
                agent
            })
        })
        .collect();
    let (mut arrived, mut number_inputs, mut newest_input) = (0.0, 0, 0);
    let mut last_sent_at = None;
    loop {
        // The last stimuli can still wait for the ones before them. And nothing may come twice, so it listens a while longer
        if last_sent_at.is_none() && sending.iter().all(|agent| agent.is_finished()) {
            last_sent_at = Some(Instant::now());
        }
        let listens_since = last_sent_at.map_or(Duration::ZERO, |last_sent_at| last_sent_at.elapsed());
        if listens_since > LIMIT || (arrived >= STIMULI as f32 * 0.5 && listens_since > TIME_BETWEEN_BURSTS * 20) {
            break;
        }
        while let Ok(input) = FeagiChannelReceiver::try_recv(&stand.burst_loop.input) {
            number_inputs += u32::from(charge(&input) > 0.0);
            arrived += charge(&input);
            newest_input = input.number;
        }
        let mut output = BurstOutput::new_for_recycler();
        output.state = BurstLoopState::Running;
        output.newest_input = newest_input;
        output.time_between_bursts = TIME_BETWEEN_BURSTS;
        // There is no room if the worker is late. The next one says the same
        let _ = FeagiChannelTransmitter::try_send(&stand.burst_loop.output, output);
        std::thread::sleep(TIME_BETWEEN_BURSTS);
    }
    let agents: Vec<_> = sending.into_iter().map(|agent| agent.join().unwrap()).collect();
    assert_eq!(arrived, STIMULI as f32 * 0.5);
    assert!(number_inputs < STIMULI, "{number_inputs} inputs");
    agents.into_iter().for_each(Connection::close);
    stand.stop();
}

/// The burst loop throws away what comes during a pause, and only reports pauses that last a while
#[test]
fn stimuli_go_on_after_a_pause() {
    let stand = Stand::start(4);
    let agent = stimulating_agent(&stand, "rewards".to_string());
    send(&agent, 1, 0, 0, 1.0);
    let (lost, _) = next_charge(&stand);
    // Another waits for the first to be used, which never happens
    send(&agent, 2, 0, 0, 0.25);
    std::thread::sleep(Duration::from_millis(100));
    report(&stand, BurstLoopState::Running, lost - 1);
    let asking = next_input(&stand).expect("the worker asks again");
    assert_eq!((asking.number, charge(&asking)), (lost + 1, 0.0));
    report(&stand, BurstLoopState::Running, asking.number);
    let (second, second_charge) = next_charge(&stand);
    assert_eq!(second_charge, 0.25);

    // Nothing from before a longer pause is given after it
    send(&agent, 3, 0, 0, 0.5);
    std::thread::sleep(Duration::from_millis(100));
    report(&stand, BurstLoopState::Paused, second - 1);
    std::thread::sleep(Duration::from_millis(100));
    send(&agent, 4, 0, 0, 0.75);
    assert_eq!(next_charge(&stand).1, 0.75);
    agent.close();
    stand.stop();
}

#[test]
fn a_stimulus_is_given_after_the_last_agent_left() {
    let stand = Stand::start(4);
    let agent = stimulating_agent(&stand, "rewards".to_string());
    send(&agent, 1, 0, 0, 1.0);
    let (first, _) = next_charge(&stand);
    // A brain this slow takes data that is older than the agent is kept
    let period = Duration::from_secs(5);
    report_with_period(&stand, BurstLoopState::Running, first - 1, period);
    send(&agent, 2, 0, 0, 0.5);
    std::thread::sleep(Duration::from_millis(100));
    agent.close();
    // The agent is removed
    stand.next_of_kind(UnitAreasQuestionKind::Release);
    let mut newest = first;
    while let Ok(input) = FeagiChannelReceiver::try_recv(&stand.burst_loop.input) {
        assert_eq!(charge(&input), 0.0, "before the first was used");
        newest = input.number;
    }
    report_with_period(&stand, BurstLoopState::Running, newest, period);
    let (second, second_charge) = next_charge(&stand);
    assert_eq!(second_charge, 0.5);
    report_with_period(&stand, BurstLoopState::Running, second, period);
    let last = next_input(&stand).expect("the burst loop is told that nobody listens");
    assert_eq!((last.output, charge(&last)), (BurstOutputChoice::Nothing, 0.0));
    stand.stop();
}

//endregion
