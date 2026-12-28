//! A motor value is in one brain frame only, so an agent that doesn't get that frame has to hear of it from a later one

use super::slow_genome_manager::Stand;
use super::*;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::quantization::quantizable::QuantizedElementBase;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstLoopState, BurstOutputArea};
use crate::feagi_genome::basis::cortical_unit::MotorUnit;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{Stimuli, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasQuestionKind};

const DEPTH_OF_MOTOR: u32 = 9;

/// An agent that wants 5 motor frames a second of a brain of 30 bursts a second gets those of bursts 1, 7, 13 and so on.
/// Gives the motor value and if the body may move at each burst the agent heard of
fn drive(motor: CorticalUnitSpawnRequest, fires: impl Fn(u32) -> Vec<(u32, [u32; 3])>, last: u32, has_stop_timer: bool) -> Vec<(u32, bool, f32)> {
    let stand = Stand::start(4);
    let (address, units) = (stand.address, [proximity(), motor]);
    let asked = units;
    let (connected, is_connected) = mpsc::channel();
    let agent = std::thread::spawn(move || {
        let mut agent = FeagiAgent::new(network(address), test_uuid("misses"), id("misses"), &asked, SafeStop::LeftToController).unwrap();
        if has_stop_timer {
            agent.stop_without_brain(Duration::from_millis(450)).expect("a stop time");
        }
        agent.set_motor_rate(Some(5.0));
        let (mut heard, start, mut value) = (Vec::<(u32, bool, f32)>::new(), Instant::now(), 0.0);
        while heard.last().is_none_or(|(burst, ..)| *burst < last) && start.elapsed() < LIMIT {
            value = if value < 0.5 { 1.0 } else { 0.0 };
            agent.set_sensor(PROXIMITY, 0, 0, &[value]).unwrap();
            agent.send();
            agent.allow_motion();
            match agent.next_event(Duration::from_millis(10)) {
                AgentEvent::Connected { .. } => connected.send(()).unwrap(),
                AgentEvent::Burst(report) => {
                    let value = agent.motor_values(MOTOR, 0).map_or(0.0, |values| values[0]);
                    heard.push((report.burst, agent.may_move(), value));
                }
                _ => {}
            }
        }
        agent.disconnect();
        heard
    });
    stand.answer_with_areas(&units, 30.0);
    is_connected.recv_timeout(LIMIT).expect("connected");
    let layouts = layouts(&units);
    let period = Duration::from_secs(1) / 30;
    let (mut burst, mut newest_input, mut next_burst) = (0, 0, Instant::now());
    while !agent.is_finished() {
        while let Ok(input) = stand.burst_loop.input.try_recv_ref() {
            newest_input = input.number;
        }
        if Instant::now() >= next_burst {
            next_burst += period;
            burst += 1;
            if let Ok(mut output) = stand.burst_loop.output.try_send_ref() {
                output.state = BurstLoopState::Running;
                output.burst = burst;
                output.newest_input = newest_input;
                output.time_between_bursts = period;
                output.areas.clear();
                output.fired.clear();
                output.charges.clear();
                for (area, voxel) in fires(burst) {
                    let coordinates = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(voxel.map(|axis| axis as usize));
                    let neuron = layouts[area as usize].voxel_neuron_to_index(&coordinates, QuantizedElementBase::QUANT_ZERO);
                    output.fired.push(neuron);
                    output.areas.push(BurstOutputArea {
                        area: EngineCorticalIndex::new(area),
                        number_fired: 1,
                        has_charges: false,
                    });
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let heard = agent.join().expect("the agent");
    stand.stop();
    heard
}

fn at(heard: &[(u32, bool, f32)], burst: u32) -> (bool, f32) {
    let found = heard.iter().find(|(of, ..)| *of == burst);
    let (_, may_move, value) = found.unwrap_or_else(|| panic!("no burst {burst} in {heard:?}"));
    (*may_move, *value)
}

/// A rotary motor keeps its last value: 1 at the first voxel of its depth, -1 at the last
#[test]
fn a_value_that_fired_in_a_burst_without_a_frame_still_arrives() {
    let motor = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor));
    let fires = |burst| match burst {
        61 => vec![(1, [0, 0, 0])],
        63 => vec![(1, [0, 0, DEPTH_OF_MOTOR - 1])],
        _ => Vec::new(),
    };
    // Both at the same time
    std::thread::scope(|scope| {
        for has_stop_timer in [false, true] {
            scope.spawn(move || {
                let heard = drive(motor, fires, 67, has_stop_timer);
                assert_eq!(at(&heard, 61), (true, 1.0));
                assert_eq!(at(&heard, 67), (true, -1.0), "what fired at burst 63 is lost");
            });
        }
    });
}

/// The areas of the units below, by their numbers in the frames
const ROTARY: u32 = 0;
const MUSCLE: u32 = 1;
const TARGET: u32 = 2;
const STEP: u32 = 3;
const SPEED: u32 = 4;

/// A brain whose burst loop is the test, and an agent that sees all of each frame
struct Lockstep {
    stand: Stand,
    link: Connection,
    layouts: Vec<NeuronLayoutVoxel<Fiq>>,
    units: [CorticalUnitSpawnRequest; 3],
    burst: u32,
    /// The data frame the burst loop says it used
    newest_input: u32,
}

fn register(stand: &Stand, name: &'static str, units: &[CorticalUnitSpawnRequest; 3]) -> Connection {
    let (address, asked) = (stand.address, *units);
    let agent = std::thread::spawn(move || connection(address, name, &asked).expect("registered"));
    stand.answer_with_areas(units, 30.0);
    agent.join().expect("the agent")
}

impl Lockstep {
    fn new() -> Self {
        Self::with([MotorUnit::RotaryMotor, MotorUnit::Muscle, MotorUnit::PositionalServo])
    }

    fn with(motors: [MotorUnit; 3]) -> Self {
        let stand = Stand::start(4);
        let units = motors.map(|motor| CorticalUnitSpawnRequest::new(Unit::Motor(motor)));
        let link = register(&stand, "all of it", &units);
        let layouts = layouts(&units);
        Self { stand, link, layouts, units, burst: 0, newest_input: 0 }
    }

    /// One burst, in which these fired: area, column and depth
    fn run(&mut self, state: BurstLoopState, fired: &[(u32, u32, u32)]) {
        self.burst += 1;
        while self.stand.burst_loop.input.try_recv_ref().is_ok() {}
        let mut output = self.stand.burst_loop.output.try_send_ref().expect("room");
        output.state = state;
        output.burst = self.burst;
        output.newest_input = self.newest_input;
        output.time_between_bursts = Duration::from_secs(1) / 30;
        output.areas.clear();
        output.fired.clear();
        output.charges.clear();
        for (area, x, z) in fired {
            let coordinates = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([*x as usize, 0, *z as usize]);
            output.fired.push(self.layouts[*area as usize].voxel_neuron_to_index(&coordinates, QuantizedElementBase::QUANT_ZERO));
            output.areas.push(BurstOutputArea {
                area: EngineCorticalIndex::new(*area),
                number_fired: 1,
                has_charges: false,
            });
        }
    }

    /// Runs a burst and gives the areas of its frame with their ages
    fn burst(&mut self, fired: &[(u32, u32, u32)]) -> Vec<(u16, u8)> {
        self.run(BurstLoopState::Running, fired);
        let start = Instant::now();
        loop {
            let burst = self.burst;
            let read = self.link.read_next(|header, areas| {
                let all = || areas.up_to_age(u8::MAX).map(|area| (area.number, area.age)).collect::<Vec<_>>();
                (header.burst == burst && header.has_motor_values).then(all)
            });
            match read.expect("open") {
                Some(Some(mut areas)) => {
                    areas.sort_unstable();
                    return areas;
                }
                _ => assert!(start.elapsed() < LIMIT, "no frame of burst {burst}"),
            }
        }
    }

    fn answer(&self, kind: UnitAreasAnswerKind) {
        let answer = UnitAreasAnswer {
            units_apart: Default::default(),
            changed_sensors: Default::default(),
            number: 0,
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
        };
        FeagiChannelTransmitter::try_send(&self.stand.answers, answer).ok().expect("room");
        std::thread::sleep(Duration::from_millis(50));
    }

    fn stop(self) {
        self.link.close();
        self.stand.stop();
    }
}

fn layouts(units: &[CorticalUnitSpawnRequest]) -> Vec<NeuronLayoutVoxel<Fiq>> {
    units
        .iter()
        .flat_map(|unit| unit.check().expect("a unit").areas(0).map(|area| area.size()))
        .map(|size| {
            let [x, y, z] = size.map(|side| side as usize);
            NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
                DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, 1]),
            )
        })
        .collect()
}

const ROTARY_AND_MUSCLE: [(u32, u32, u32); 4] = [(ROTARY, 0, 0), (MUSCLE, 0, 0), (TARGET, 0, 0), (SPEED, 0, 0)];

/// A pose can move a body, so it is repeated. An on/off output is off when silent, so it isn't
#[test]
fn a_pose_is_repeated_and_an_on_off_output_is_not() {
    let mut brain = Lockstep::with([MotorUnit::PoseEstimation, MotorUnit::DigitalGpioOutput, MotorUnit::RotaryMotor]);
    assert_eq!(brain.burst(&[(0, 0, 0), (1, 0, 0)]), [(0, 0), (1, 0)]);
    assert_eq!(brain.burst(&[]), [(0, 1)]);
    brain.stop();
}

#[test]
fn steps_and_muscles_are_not_repeated_and_a_step_ends_the_position_before_it() {
    let mut brain = Lockstep::new();
    assert_eq!(brain.burst(&ROTARY_AND_MUSCLE), [(0, 0), (1, 0), (2, 0), (4, 0)]);
    assert_eq!(brain.burst(&[]), [(0, 1), (2, 1), (4, 1)], "no muscle");
    assert_eq!(brain.burst(&[(STEP, 0, 0)]), [(0, 2), (3, 0), (4, 2)], "no position before the step");
    assert_eq!(brain.burst(&[]), [(0, 3), (4, 3)], "no step");
    brain.stop();
}

#[test]
fn nothing_from_before_a_pause_or_a_new_agent_is_repeated() {
    let mut brain = Lockstep::new();
    let rotary = [(ROTARY, 0, 0)];

    brain.burst(&rotary);
    brain.run(BurstLoopState::Paused, &[]);
    assert_eq!(brain.burst(&[]), [], "the brain was busy");

    brain.burst(&rotary);
    brain.answer(UnitAreasAnswerKind::Held);
    brain.answer(UnitAreasAnswerKind::Released);
    assert_eq!(brain.burst(&[]), [], "it was paused");

    brain.burst(&rotary);
    let other = register(&brain.stand, "another", &brain.units);
    assert_eq!(brain.burst(&[]), [], "another agent registered");
    other.close();

    brain.burst(&rotary);
    brain.answer(UnitAreasAnswerKind::AreasChanged);
    brain.stand.next_of_kind(UnitAreasQuestionKind::AreasChangedSeen);
    brain.stand.next_of_kind(UnitAreasQuestionKind::Release);
    // That of the other agent, which was still kept
    brain.stand.next_of_kind(UnitAreasQuestionKind::Release);
    brain.link = register(&brain.stand, "all of it", &brain.units);
    assert_eq!(brain.burst(&[]), [], "the areas changed");

    // The burst loop stood still, so the values of two bursts are held back
    std::thread::sleep(Duration::from_millis(600));
    for _ in 0..2 {
        brain.run(BurstLoopState::Running, &rotary);
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(brain.burst(&[]), [], "what was held back");
    brain.stop();
}

/// The burst loop said that it stood still for an edit, and FEAGI was paused before anybody read it
#[test]
fn a_standstill_from_before_a_pause_does_not_end_the_pause() {
    let mut brain = Lockstep::new();
    for round in 0..10 {
        brain.burst(&[]);
        brain.run(BurstLoopState::Paused, &[]);
        brain.answer(UnitAreasAnswerKind::Held);
        // Still computed when FEAGI was paused
        brain.run(BurstLoopState::Running, &[(ROTARY, 0, 0)]);
        std::thread::sleep(Duration::from_millis(50));
        let mut states = Vec::new();
        while let Some(state) = brain.link.read_next(|header, _| header.state).expect("open") {
            states.push(state);
        }
        assert!(!states.contains(&crate::feagi_agent_loop::frames::BrainState::Running), "round {round}: {states:?}");
        brain.answer(UnitAreasAnswerKind::Released);
    }
    brain.stop();
}

#[test]
fn nothing_is_repeated_after_a_burst_output_got_lost() {
    let mut brain = Lockstep::new();
    brain.burst(&[(ROTARY, 0, 0)]);
    // The output of a burst that never gets to the worker
    brain.burst += 1;
    assert_eq!(brain.burst(&[]), []);
    brain.stop();
}

#[test]
fn nothing_is_repeated_after_input_was_used_too_late() {
    let mut brain = Lockstep::new();
    let (address, sensors) = (brain.stand.address, [proximity()]);
    let sensing = std::thread::spawn(move || connection(address, "sensing", &[proximity()]).expect("registered"));
    brain.stand.answer_with_areas(&sensors, 30.0);
    let sensing = sensing.join().expect("the agent");
    std::thread::sleep(Duration::from_millis(100));

    sensing.send_sensor_frame(&sensor_frame(&sensing, 1, 0, 0));
    let start = Instant::now();
    let input = loop {
        if let Some(number) = brain.stand.burst_loop.input.try_recv_ref().ok().filter(|input| !input.signals.is_empty()).map(|input| input.number) {
            break number;
        }
        assert!(start.elapsed() < LIMIT, "no input");
        std::thread::sleep(Duration::from_millis(1));
    };
    // The bursts go on for longer than data may be old, without using it
    for _ in 0..18 {
        brain.run(BurstLoopState::Running, &[]);
        std::thread::sleep(Duration::from_millis(33));
    }
    brain.burst(&[(ROTARY, 0, 0)]);
    assert_eq!(brain.burst(&[]), [(0, 1)]);
    brain.newest_input = input;
    for _ in 0..2 {
        brain.run(BurstLoopState::Running, &[(ROTARY, 0, 0)]);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(brain.burst(&[]), [], "made from old input, or kept before it was used");
    sensing.close();
    brain.stop();
}

/// A burst that was still computed when FEAGI was paused comes out after it said so
#[test]
fn a_burst_that_was_computed_as_feagi_was_paused_moves_nothing() {
    let mut brain = Lockstep::new();
    assert_eq!(brain.burst(&[(ROTARY, 0, 0)]), [(ROTARY as u16, 0)]);
    brain.answer(UnitAreasAnswerKind::Held);
    std::thread::sleep(Duration::from_millis(100));
    brain.run(BurstLoopState::Running, &[(ROTARY, 0, 0)]);
    // Short frames and a pause without motor values are left out by `read_next`
    let (burst, start) = (brain.burst, Instant::now());
    while start.elapsed() < Duration::from_millis(500) {
        let moves = brain.link.read_next(|header, _| header.burst == burst && header.has_motor_values);
        assert_ne!(moves.expect("open"), Some(true), "motor values of a burst after FEAGI said it is paused");
        std::thread::sleep(Duration::from_millis(1));
    }
    brain.stand.stop();
}
