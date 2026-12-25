//! How long after FEAGI freezes, or the network to it is cut, a body stops. A burst loop that hangs while the rest of
//! FEAGI runs can't be made from here: see the tests of the agent loop

use super::area_locks::Brain;
use super::genome::connected_genome;
use super::slow_genome_manager::Stand;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use super::*;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::BurstLoopState;
use feagi_genome::genome_worker::genome_server::unit_areas::{FoundUnitArea, Stimuli, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasQuestionKind};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::thread;

/// Without a freeze for this long, a body must never have to stop
const STEADY: Duration = Duration::from_secs(2);

fn body() -> [CorticalUnitSpawnRequest; 2] {
    [proximity(), servo()]
}

fn body_genome(rate: f64) -> GenomeStorageLiteOrFull<Fiq> {
    connected_genome(rate, &body(), &[])
}

fn body_agent(address: SocketAddr) -> FeagiAgent {
    FeagiAgent::new(network(address), id("body"), &body(), SafeStop::LeftToController).unwrap()
}

/// The program's loop for this long, or until its body may not move. Says when that was, after the start
fn run(agent: &mut FeagiAgent, time: Duration) -> Option<Duration> {
    let start = Instant::now();
    while start.elapsed() < time {
        agent.next_event(Duration::from_millis(1));
        if !agent.may_move() {
            return Some(start.elapsed());
        }
    }
    None
}

fn move_steadily(agent: &mut FeagiAgent, time: Duration) {
    let start = Instant::now();
    while !agent.allow_motion() {
        agent.next_event(Duration::from_millis(1));
        assert!(start.elapsed() < LIMIT, "no motion allowed");
    }
    let stopped = run(agent, time);
    assert_eq!(stopped, None, "stopped although nothing froze");
}

/// How long after `freeze` the body had to stop, if it froze this long after the body started to move
fn stops_after(agent: &mut FeagiAgent, wait: Duration, freeze: impl FnOnce()) -> Duration {
    move_steadily(agent, wait);
    let frozen = Instant::now();
    freeze();
    let asked = frozen.elapsed();
    let stopped = run(agent, LIMIT).expect("the body stops");
    assert!(!agent.may_move());
    asked + stopped
}

/// The brain of [`stop_of_the_process`], in a process of its own. Does nothing in a normal run
#[test]
fn serve_a_body() {
    let Ok(address) = std::env::var("FEAGI_TEST_BODY_BRAIN") else { return };
    let (address, rate) = address.split_once(' ').expect("an address and a rate");
    let genome = body_genome(rate.parse().expect("a rate"));
    let _brain = start_brain_with_genome(address.parse().expect("an address"), free_address(), genome);
    thread::sleep(Duration::from_secs(600));
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(address: SocketAddr, rate: f64) -> Process {
    Process(
        Command::new(std::env::current_exe().expect("this program"))
            .args(["freeze::serve_a_body", "--exact"])
            .env("FEAGI_TEST_BODY_BRAIN", format!("{address} {rate}"))
            .stdout(Stdio::null())
            .spawn()
            .expect("a brain"),
    )
}

fn signal(process: &Process, name: &str) {
    assert!(Command::new("kill").args([name, &process.0.id().to_string()]).status().expect("kill").success());
}

fn stop_of_the_process(brain: &Process, address: SocketAddr, wait: Duration) -> Duration {
    let mut agent = body_agent(address);
    let after = stops_after(&mut agent, wait, || signal(brain, "-STOP"));
    signal(brain, "-CONT");
    agent.disconnect();
    after
}

/// Passes on what comes, until told to cut. Then it swallows everything, as a pulled cable does
fn forward(mut from: TcpStream, mut to: TcpStream, cut: mpsc::Receiver<()>) {
    let mut buffer = [0; 1 << 16];
    let mut is_cut = false;
    while let Ok(length @ 1..) = from.read(&mut buffer) {
        is_cut |= cut.try_recv().is_ok();
        if !is_cut && to.write_all(&buffer[..length]).is_err() {
            break;
        }
    }
}

/// An address that leads to `brain`, and what cuts each direction: to the brain, and from it
fn cable(brain: SocketAddr) -> (SocketAddr, mpsc::Sender<()>, mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let address = listener.local_addr().expect("an address");
    let (cut_to_brain, to_brain_is_cut) = mpsc::channel();
    let (cut_from_brain, from_brain_is_cut) = mpsc::channel();
    thread::spawn(move || {
        let (agent, _) = listener.accept().expect("the agent connects");
        let brain = TcpStream::connect(brain).expect("the brain listens");
        let (from_brain, to_agent) = (brain.try_clone().expect("a stream"), agent.try_clone().expect("a stream"));
        thread::spawn(move || forward(from_brain, to_agent, from_brain_is_cut));
        forward(agent, brain, to_brain_is_cut);
    });
    (address, cut_to_brain, cut_from_brain)
}

#[derive(Clone, Copy)]
enum Cut {
    Both,
    ToBrain,
    FromBrain,
}

fn cut_of_the_network(brain: SocketAddr, wait: Duration, cut: Cut) -> Duration {
    let (address, cut_to_brain, cut_from_brain) = cable(brain);
    let mut agent = body_agent(address);
    let after = stops_after(&mut agent, wait, || {
        if matches!(cut, Cut::Both | Cut::ToBrain) {
            cut_to_brain.send(()).expect("a cable");
        }
        if matches!(cut, Cut::Both | Cut::FromBrain) {
            cut_from_brain.send(()).expect("a cable");
        }
    });
    agent.disconnect();
    after
}

/// `FEAGI_FREEZE_RUNS` repeats each freeze, each time at another moment within a burst
#[test]
fn a_body_stops_within_half_a_second_of_any_freeze() {
    let runs = std::env::var("FEAGI_FREEZE_RUNS").ok().and_then(|runs| runs.parse().ok()).unwrap_or(1_u32);
    let mut late = Vec::new();
    for rate in [6.0, 7.0, 10.0, 30.0, 100.0] {
        let brain = Brain::start_with_genome(body_genome(rate));
        let address = free_address();
        let process = serve(address, rate);
        let mut longest = [Duration::ZERO; 4];
        for run in 0..runs {
            let wait = Duration::from_millis(600) + Duration::from_secs_f64(f64::from(run) / f64::from(runs) / rate);
            let times = [
                stop_of_the_process(&process, address, wait),
                cut_of_the_network(brain.zenoh, wait, Cut::Both),
                cut_of_the_network(brain.zenoh, wait, Cut::FromBrain),
                cut_of_the_network(brain.zenoh, wait, Cut::ToBrain),
            ];
            longest.iter_mut().zip(times).for_each(|(longest, time)| *longest = time.max(*longest));
        }
        let cases = ["process stops", "network cut", "cut from the brain", "cut to the brain"];
        for (what, after) in cases.into_iter().zip(longest) {
            println!("freeze at {rate} Hz, {what}: longest of {runs}: {} ms", after.as_millis());
            if after > Duration::from_millis(500) {
                late.push((rate, what, after));
            }
        }
        brain.stop();
    }
    assert!(late.is_empty(), "{late:?}");
}

/// An edit makes FEAGI stand still for a moment by itself
#[test]
fn an_edit_does_not_stop_a_body() {
    for rate in [10.0, 30.0] {
        let brain = Brain::start_with_genome(body_genome(rate));
        let mut agent = body_agent(brain.zenoh);
        move_steadily(&mut agent, STEADY);
        let area = brain.sensor();
        let edit = serde_json::json!({ "cortical_id": area, "neuron_fire_threshold": 2.0 });
        let (status, body) = brain.call("PUT", "/v1/cortical_area/cortical_area", &edit.to_string());
        assert_eq!(status, 200, "{body}");
        assert_eq!(run(&mut agent, STEADY), None, "at {rate} Hz");
        agent.disconnect();
        brain.stop();
    }
}

/// Motor values that come seldom, and a program that looks seldom: neither stops a body by itself, nor hides a freeze
/// The lowest rates that the doc of `set_motor_rate` names
#[test]
fn a_body_keeps_moving_at_the_lowest_motor_rate_on_the_slowest_brain_for_it() {
    let brain = Brain::start_with_genome(body_genome(10.0));
    let mut agent = body_agent(brain.zenoh);
    agent.set_motor_rate(Some(5.0));
    move_steadily(&mut agent, STEADY * 3);
    agent.disconnect();
    brain.stop();
}

#[test]
fn a_low_motor_rate_and_a_slow_program_still_stop_in_time() {
    let brain = Brain::start_with_genome(body_genome(30.0));
    let (address, cut_to_brain, cut_from_brain) = cable(brain.zenoh);
    let mut agent = body_agent(address);
    agent.set_motor_rate(Some(5.0));
    move_steadily(&mut agent, STEADY);
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(100));
        agent.next_event(Duration::from_millis(1));
        assert!(agent.may_move(), "a program that looks every 100 ms");
    }
    cut_to_brain.send(()).expect("a cable");
    cut_from_brain.send(()).expect("a cable");
    thread::sleep(Duration::from_millis(500));
    assert!(!agent.may_move(), "asked before reading anything");
    agent.disconnect();
    brain.stop();
}

/// A slow brain moves a body too, and takes longer to be missed
#[test]
fn a_slow_brain_moves_a_body_and_is_missed_after_three_bursts() {
    for rate in [1.0, 3.0, 5.0] {
        let brain = Brain::start_with_genome(body_genome(rate));
        let (address, cut_to_brain, cut_from_brain) = cable(brain.zenoh);
        let mut agent = body_agent(address);
        let after = stops_after(&mut agent, STEADY, || {
            cut_to_brain.send(()).expect("a cable");
            cut_from_brain.send(()).expect("a cable");
        });
        println!("freeze at {rate} Hz, network cut: stop after {} ms", after.as_millis());
        assert!(after <= Duration::from_secs_f64(3.0 / rate) + Duration::from_millis(100), "{after:?}");
        agent.disconnect();
        brain.stop();
    }
}

/// Plays the burst loop: bursts, takes input, and pauses for as long as told, saying so as the burst loop does
fn burst_until_done(stand: &mut Stand, period: Duration, pauses: &mpsc::Receiver<Duration>, is_done: impl Fn() -> bool) {
    let (mut burst, mut newest_input, mut pause_until, mut report_at) = (0, 0, None, Instant::now());
    let mut next_burst = Instant::now();
    while !is_done() {
        if let Ok(length) = pauses.try_recv() {
            pause_until = Some(Instant::now() + length);
            report_at = Instant::now() + Duration::from_millis(100);
        }
        let is_paused = pause_until.is_some_and(|until| Instant::now() < until);
        while let Ok(input) = stand.burst_loop.input.try_recv_ref() {
            // Thrown away while paused
            if !is_paused {
                newest_input = input.number;
            }
        }
        if !is_paused && pause_until.take().is_some() {
            next_burst = Instant::now();
        }
        let due = if is_paused { report_at } else { next_burst };
        if Instant::now() >= due {
            if is_paused {
                report_at += Duration::from_millis(100);
            } else {
                next_burst += period;
                burst += 1;
            }
            if let Ok(mut output) = stand.burst_loop.output.try_send_ref() {
                output.state = if is_paused { BurstLoopState::Paused } else { BurstLoopState::Running };
                output.burst = burst;
                output.newest_input = newest_input;
                output.time_between_bursts = period;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
}

/// The brain's side of a registration of [`body`]: its areas, one after the other in the engine
fn answer_registration(stand: &Stand, rate: f64) {
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    let requests = body();
    let asked = requests.iter().enumerate().flat_map(|(unit, request)| request.clone().check().expect("a unit").areas(0).map(move |area| (unit, area)));
    let areas = asked
        .enumerate()
        .map(|(index, (unit, area))| FoundUnitArea {
            unit: unit as u8,
            unit_area: area.unit_area(),
            size: area.size(),
            engine_index: EngineCorticalIndex::new(index as u32),
            layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
                DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([area.size()[0] as usize, area.size()[1] as usize, area.size()[2] as usize, 1]),
            ),
        })
        .collect();
    let answer = UnitAreasAnswer {
        number,
        kind: UnitAreasAnswerKind::Find,
        areas,
        stimulated_areas: Vec::new(),
        death_signal: None,
        bursts_per_second: rate,
        refused: None,
        size_conflicts: Vec::new(),
        created: Vec::new(),
        stimuli: Stimuli::default(),
    };
    FeagiChannelTransmitter::try_send(&stand.answers, answer).ok().expect("room");
}

/// FEAGI throws input away while it pauses, so the agent must not take a cut towards it for the pause
#[test]
fn a_cut_towards_the_brain_just_before_a_pause_of_its_own_stops_a_body_in_time() {
    let runs = std::env::var("FEAGI_FREEZE_RUNS").ok().and_then(|runs| runs.parse().ok()).unwrap_or(1_u32);
    let mut late = Vec::new();
    for rate in [6.0, 10.0, 30.0, 100.0] {
        let period = Duration::from_secs_f64(1.0 / rate);
        let pause = Duration::from_millis(220);
        let mut longest = Duration::ZERO;
        for run_number in 0..runs {
            let wait = Duration::from_millis(600) + period.mul_f64(f64::from(run_number) / f64::from(runs));
            let mut stand = Stand::start(4);
            let (address, cut_to_brain, _cut_from_brain) = cable(stand.address);
            let (pauses, told) = mpsc::channel();
            let body = thread::spawn(move || {
                let mut agent = body_agent(address);
                move_steadily(&mut agent, wait);
                // Without a cut the body moves on through the pause
                pauses.send(pause).expect("a burst loop");
                assert_eq!(run(&mut agent, STEADY), None, "stopped in a pause at {rate} Hz");
                let after = stops_after(&mut agent, wait, || {
                    cut_to_brain.send(()).expect("a cable");
                    pauses.send(pause).expect("a burst loop");
                });
                agent.disconnect();
                after
            });
            // The agent's thread makes the network connection that the question comes from
            answer_registration(&stand, rate);
            burst_until_done(&mut stand, period, &told, || body.is_finished());
            longest = longest.max(body.join().expect("the body"));
            stand.stop();
        }
        println!("cut before a pause at {rate} Hz: longest of {runs}: {} ms", longest.as_millis());
        if longest > Duration::from_millis(500) {
            late.push((rate, longest));
        }
    }
    assert!(late.is_empty(), "{late:?}");
}
