//! One sensor value goes into a running brain, and one motor value comes back out: the real brain server, the real
//! agent library, and Zenoh between them

// Refusals hold every area that does not fit
#![allow(clippy::result_large_err)]

#[cfg(feature = "old-formats")]
#[path = "live_data/agent_questions.rs"]
mod agent_questions;
#[path = "live_data/area_kinds.rs"]
mod area_kinds;
#[cfg(feature = "old-formats")]
#[path = "live_data/area_creation.rs"]
mod area_creation;
#[path = "live_data/area_locks.rs"]
mod area_locks;
#[path = "live_data/area_reset.rs"]
mod area_reset;
#[path = "live_data/death_and_rate.rs"]
mod death_and_rate;

#[cfg(unix)]
#[path = "live_data/freeze.rs"]
mod freeze;
#[path = "live_data/gaze.rs"]
mod gaze;
#[path = "live_data/genome.rs"]
mod genome;
#[path = "live_data/learned_files.rs"]
mod learned_files;
#[path = "live_data/learned_recall.rs"]
mod learned_recall;
#[path = "live_data/lost_motor_values.rs"]
mod lost_motor_values;
#[path = "live_data/manual_stimulation.rs"]
mod manual_stimulation;
#[path = "live_data/midi.rs"]
mod midi;
#[path = "live_data/motor_limits.rs"]
mod motor_limits;
#[path = "live_data/motor_strengths.rs"]
mod motor_strengths;
#[path = "live_data/new_units.rs"]
mod new_units;
#[path = "live_data/old_data.rs"]
mod old_data;
#[path = "live_data/old_motor_values.rs"]
mod old_motor_values;
#[path = "live_data/ordered.rs"]
mod ordered;
#[path = "live_data/pictures.rs"]
mod pictures;
#[path = "live_data/released_files.rs"]
mod released_files;
#[path = "live_data/sliders.rs"]
mod sliders;
#[path = "live_data/slow_genome_manager.rs"]
mod slow_genome_manager;
#[path = "live_data/stimulation.rs"]
mod stimulation;
#[path = "live_data/wheel_after_stimulus.rs"]
mod wheel_after_stimulus;

use super::ports;

use crate::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use core::time::Duration;
use crate::feagi_agent_loop::agent::{AgentEvent, BurstReport, FeagiAgent, LostReason};
use crate::feagi_agent_loop::connection::{Connection, ConnectionError};
use crate::feagi_agent_loop::frames::is_newer;
use crate::feagi_agent_loop::frames::{read_brain_frame, FrameError, FrameWriter, SensorHeader};
use crate::feagi_agent_loop::registration::{AgentRegistrationReply, CorticalIdBytes, FeagiAgentIdentifier, RegistrationRefusal, test_uuid, REGISTRATION_VERSION};
use crate::feagi_agent_loop::safe_stop::SafeStop;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, SensorUnit, Unit};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use crate::feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::{ZenohConfiguration, ZenohConfigurationBuilder};
use crate::feagi_interop::transport::zenoh::zenoh_worker_builder::{ZenohWorkerBuilder, ZenohWorkerRequests};
use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::ZenohQueryReply;
use genome::{count_motor, proximity, sensor_to_motor_genome, servo, Fiq, DEPTH};
use ports::free_address;
use std::collections::HashMap;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Instant;

/// This test program again, to run one test of the module `module` in a process of its own
fn child_test(module: &str, test: &str) -> std::process::Command {
    let (_, module) = module.split_once("::").expect("the crate and the module");
    let name = format!("{module}::{test}");
    let program = std::env::current_exe().expect("this program");
    let command = || {
        let mut command = std::process::Command::new(&program);
        command.args([name.as_str(), "--exact"]);
        command
    };
    // A name that matches nothing would end at once and leave the parent to time out
    let listed = command().arg("--list").output().expect("the list of tests").stdout;
    assert!(
        String::from_utf8_lossy(&listed).contains(&format!("{name}: test")),
        "no test {name} for the child process"
    );
    command()
}

const BURSTS_PER_SECOND: f64 = 30.0;
const PROXIMITY: usize = 0;
const MOTOR: usize = 1;

/// Bursts from the one that uses a sensor value to the one that gives the motor value, through one connection. The
/// same as in the old core
const DELAY: u32 = 1;

/// Longer than finding out that something is gone, and finding it again
const LIMIT: Duration = Duration::from_secs(15);

//region Set up

fn start_brain(zenoh_address: SocketAddr) -> DesignerBrainServerWorker {
    start_brain_with_rest(zenoh_address, free_address())
}

fn start_brain_with_rest(zenoh_address: SocketAddr, rest_address: SocketAddr) -> DesignerBrainServerWorker {
    start_brain_with_genome(zenoh_address, rest_address, sensor_to_motor_genome(BURSTS_PER_SECOND))
}

fn start_brain_with_genome(
    zenoh_address: SocketAddr,
    rest_address: SocketAddr,
    initial_genome: GenomeStorageLiteOrFull<Fiq>,
) -> DesignerBrainServerWorker {
    start_brain_that(zenoh_address, rest_address, initial_genome, false)
}

fn start_brain_that(
    zenoh_address: SocketAddr,
    rest_address: SocketAddr,
    initial_genome: GenomeStorageLiteOrFull<Fiq>,
    creates_missing_areas: bool,
) -> DesignerBrainServerWorker {
    let mut zenoh_configuration = ZenohConfigurationBuilder::new();
    zenoh_configuration.set_ws_server_bind(zenoh_address);
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: rest_address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: creates_missing_areas,
        zenoh_configuration: zenoh_configuration.build().unwrap(),
        advertised_addresses: Default::default(),
        initial_genome,
        run_seed: 0,
        data_folder: None, built_in_genomes: Default::default(),
    };
    builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0
}

fn stop_brain(mut brain: DesignerBrainServerWorker) {
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

fn network(address: SocketAddr) -> ZenohConfiguration {
    let mut configuration = ZenohConfigurationBuilder::new();
    configuration.set_ws_client_target(address);
    configuration.build().unwrap()
}

fn id(name: &str) -> FeagiAgentIdentifier {
    FeagiAgentIdentifier::try_new(name).unwrap()
}

fn new_agent(address: SocketAddr, name: &str) -> FeagiAgent {
    FeagiAgent::new(network(address), test_uuid(name), id(name), &[proximity(), count_motor()], SafeStop::LeftToController).unwrap()
}

/// What REST finds a connected agent of this name by
fn uuid_text(name: &str) -> String {
    test_uuid(name).write_uuid_text(&mut [0; crate::feagi_io_units::agent_uuid::AGENT_UUID_TEXT_LENGTH]).to_owned()
}

fn connection(address: SocketAddr, name: &str, units: &[CorticalUnitSpawnRequest]) -> Result<Connection, ConnectionError> {
    stimulating_connection(address, name, units, &[])
}

/// As [`connection`], once the brain has seen that the other program of this agent left
fn connection_once_free(address: SocketAddr, name: &str, units: &[CorticalUnitSpawnRequest]) -> Result<Connection, ConnectionError> {
    let start = Instant::now();
    loop {
        match connection(address, name, units) {
            Err(ConnectionError::Refused(RegistrationRefusal::AgentElsewhere)) if start.elapsed() < LIMIT => {}
            outcome => return outcome,
        }
    }
}

fn stimulating_connection(
    address: SocketAddr,
    name: &str,
    units: &[CorticalUnitSpawnRequest],
    stimulated: &[CorticalIdBytes],
) -> Result<Connection, ConnectionError> {
    let units = heapless::Vec::from_slice(units).unwrap();
    Connection::open(network(address), test_uuid(name), &id(name), &units, &heapless::Vec::from_slice(stimulated).unwrap())
}

//endregion

//region What the old core does

struct OldCoreValue {
    sensor: f32,
    motor: f32,
}

/// Written by the encoder and the decoder of the old core
fn old_core_values() -> Vec<OldCoreValue> {
    let bits = |text: &str| f32::from_bits(u32::from_str_radix(text, 16).unwrap());
    include_str!("live_data/old_core_values.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let [sensor, _, motor] = line.split(' ').collect::<Vec<_>>().try_into().unwrap();
            OldCoreValue {
                sensor: bits(sensor),
                motor: bits(motor),
            }
        })
        .collect()
}

//endregion

fn next_burst(agent: &mut FeagiAgent) -> BurstReport {
    let start = Instant::now();
    let mut is_silent = false;
    loop {
        match agent.next_event(LIMIT) {
            AgentEvent::Burst(report) => return report,
            // The agent says this after a few bursts without a frame, which a busy computer reaches. It keeps the
            // connection, in case the brain was only busy. A brain that is gone makes it connect again
            AgentEvent::Lost(LostReason::Silence) => is_silent = true,
            AgentEvent::Lost(reason) => panic!("lost the brain: {reason:?}"),
            AgentEvent::Connected { .. } if is_silent => panic!("lost the brain: it stayed silent"),
            other => assert!(start.elapsed() < LIMIT, "no burst, but {other:?}"),
        }
    }
}

/// For a body that can move: allows the brain to move it, and waits for the first burst it may
fn allowed_burst(agent: &mut FeagiAgent) -> BurstReport {
    let start = Instant::now();
    while !agent.allow_motion() {
        next_burst(agent);
        assert!(start.elapsed() < LIMIT, "no motion allowed");
    }
    next_burst(agent)
}

fn motor_value(agent: &FeagiAgent, unit: usize) -> f32 {
    agent.motor_values(unit, 0).unwrap()[0]
}

/// Sends every value once the one before was used. Gives the motor value of every burst the agent said, and of each
/// value the first of those bursts that used it
fn send_values(agent: &mut FeagiAgent, values: &[OldCoreValue]) -> (HashMap<u32, (f32, bool)>, Vec<u32>) {
    let mut motor_by_burst = HashMap::new();
    let mut used_in = Vec::new();
    // The burst before the first value, too
    let report = next_burst(agent);
    motor_by_burst.insert(report.burst, (motor_value(agent, MOTOR), agent.changed_channels(MOTOR).unwrap()[0]));
    for value in values {
        agent.set_sensor(PROXIMITY, 0, 0, &[value.sensor]).unwrap();
        // The first frame with this value. Every frame from it on has it, and every frame before it has an older one
        let mut first_sent = agent.send();
        let mut waited = 0;
        loop {
            let report = next_burst(agent);
            assert_eq!(report.refused, None);
            let target = motor_value(agent, MOTOR);
            motor_by_burst.insert(report.burst, (target, agent.changed_channels(MOTOR).unwrap()[0]));
            let is_used = first_sent
                .zip(report.newest_sensor_frame)
                .is_some_and(|(first, newest)| !is_newer(first, newest));
            if is_used {
                used_in.push(report.burst);
                break;
            }
            waited += 1;
            if waited == 5 {
                // Dropped or late on the way. A busy computer can hold frames back for many bursts, so an earlier frame
                // with this value may still be the one that is used. The test must not hang on it
                agent.set_sensor(PROXIMITY, 0, 0, &[value.sensor]).unwrap();
                let sent = agent.send();
                first_sent = first_sent.or(sent);
                waited = 0;
            }
        }
    }
    for _ in 0..DELAY {
        let report = next_burst(agent);
        let target = motor_value(agent, MOTOR);
        motor_by_burst.insert(report.burst, (target, agent.changed_channels(MOTOR).unwrap()[0]));
    }

    (motor_by_burst, used_in)
}

/// Checks the delay and the motor value of one value. False if it can't: an agent that falls behind, or a network that
/// drops one, leaves out the brain frame of a burst, and then the burst that used the value can't be told
fn check_value(motor_by_burst: &HashMap<u32, (f32, bool)>, burst: u32, value: &OldCoreValue, number: usize) -> bool {
    let has = |burst: u32| motor_by_burst.contains_key(&burst);
    let missing = || {
        eprintln!(
            "value {number}: a brain frame is missing around burst {burst}, the one before arrived: {}, the one after: {}",
            has(burst.wrapping_sub(1)),
            has(burst.wrapping_add(DELAY))
        );
        false
    };
    let (true, Some(&(used, _))) = (has(burst.wrapping_sub(1)), motor_by_burst.get(&burst)) else {
        return missing();
    };
    // The burst before came, so this is the first that used the value: too early now is too early, whatever follows
    assert_ne!(used.to_bits(), value.motor.to_bits(), "value {number}: came before its delay");
    let Some(&(motor, is_moved)) = motor_by_burst.get(&burst.wrapping_add(DELAY)) else {
        return missing();
    };
    assert!(is_moved, "value {number}: the servo got nothing");
    assert_eq!(
        motor.to_bits(),
        value.motor.to_bits(),
        "value {number}: {} gives {motor} instead of {}",
        value.sensor,
        value.motor
    );
    true
}

/// Checks each motor value, its order and its delay. A value whose brain frames didn't all arrive is sent again
fn check_values(agent: &mut FeagiAgent, values: &[OldCoreValue]) {
    let (motor_by_burst, used_in) = send_values(agent, values);
    assert!(
        used_in.is_sorted_by(|a, b| b.wrapping_sub(*a) < 1 << 31 && a != b),
        "every value has a burst of its own, in order"
    );
    let mut sent_again = 0;
    for (number, (value, burst)) in values.iter().zip(&used_in).enumerate() {
        if check_value(&motor_by_burst, *burst, value, number) {
            continue;
        }
        let other = values.iter().find(|other| other.motor.to_bits() != value.motor.to_bits()).expect("two motor values");
        let was_checked = (0..5).any(|_| {
            sent_again += 1;
            let pair = [other, value].map(|value| OldCoreValue { sensor: value.sensor, motor: value.motor });
            let (motor_by_burst, used_in) = send_values(agent, &pair);
            check_value(&motor_by_burst, used_in[1], value, number)
        });
        assert!(was_checked, "value {number}: the brain frames around it never all arrived");
    }
    if sent_again > 0 {
        eprintln!("{sent_again} values were sent again for a missing brain frame, of {} values", values.len());
    }
}

#[test]
fn every_value_arrives_as_in_the_old_core() {
    let values = old_core_values();
    assert_eq!(values.len(), 1000);
    assert!(
        values.windows(2).all(|pair| pair[0].motor != pair[1].motor),
        "or a lost value could not be told"
    );

    let address = free_address();
    let brain = start_brain(address);
    let mut agent = new_agent(address, "values");
    next_burst(&mut agent);

    let start = Instant::now();
    check_values(&mut agent, &values);
    let seconds = start.elapsed().as_secs_f64();
    println!("1000 values in {seconds:.1} s, {:.1} per second", 1000.0 / seconds);
    // One value per burst takes 33.3 s. A busy computer may miss some bursts
    assert!(seconds < 60.0, "took {seconds} s");

    agent.disconnect();
    stop_brain(brain);
}

/// An agent that doesn't wait for the brain. Newer values take the place of older ones, so there is no growing queue
#[test]
fn values_that_come_faster_than_bursts_do_not_pile_up() {
    const SECONDS: u32 = 3;
    let address = free_address();
    let brain = start_brain(address);
    let values = old_core_values();
    for per_second in [200u32, 1000] {
        let mut agent = new_agent(address, "fast");
        next_burst(&mut agent);

        let mut sent = Vec::new();
        let mut used = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(SECONDS.into()) {
            while sent.len() as f64 <= start.elapsed().as_secs_f64() * f64::from(per_second) {
                let value = &values[sent.len() % values.len()];
                agent.set_sensor(PROXIMITY, 0, 0, &[value.sensor]).unwrap();
                sent.push((agent.send().expect("connected"), Instant::now(), value.motor));
            }
            if let AgentEvent::Burst(report) = agent.next_event(Duration::from_micros(200)) {
                assert_eq!(report.refused, None);
                let is_moved = agent.changed_channels(MOTOR).unwrap()[0];
                used.push((report.burst, report.newest_sensor_frame, motor_value(&agent, MOTOR), Instant::now(), is_moved));
            }
        }

        let find = |frame: Option<u32>| sent.iter().find(|(sequence, ..)| Some(*sequence) == frame);
        let mut ages: Vec<Duration> = used
            .iter()
            .filter_map(|(_, frame, _, at, _)| Some(at.saturating_duration_since(find(*frame)?.1)))
            .collect();
        // The brain frames lost in a gap may have had the motor value of the sensor frame named after it
        let mut after_gap = used.first().map(|(_, frame, ..)| *frame);
        for pair in used.windows(2) {
            let [(burst, frame, ..), (next_burst, next_frame, motor, _, is_moved)] = pair else {
                unreachable!()
            };
            if *next_burst != burst + DELAY {
                after_gap = Some(*next_frame);
                continue;
            }
            let may_be_lost = !is_moved && after_gap == Some(*frame);
            if let (Some((_, _, expected)), false) = (find(*frame), may_be_lost) {
                assert_eq!(motor, expected, "the motor value belongs to the newest sensor value");
            }
        }
        assert!(ages.len() > 20 * SECONDS as usize, "only {} bursts", ages.len());
        ages.sort();
        let (middle, oldest) = (ages[ages.len() / 2], ages[ages.len() - 1]);
        println!("{per_second} per second: the value of a burst was {middle:?} old when its frame arrived, at most {oldest:?}");
        assert!(middle < Duration::from_millis(40), "values wait: {middle:?}");
        agent.disconnect();
    }
    stop_brain(brain);
}

//region Stopping and starting

const ROUNDS: usize = 10;

fn round_values(round: usize) -> Vec<OldCoreValue> {
    old_core_values().into_iter().skip(round * 10).take(10).collect()
}

#[test]
fn the_agent_can_stop_and_start() {
    let address = free_address();
    let brain = start_brain(address);
    for round in 0..ROUNDS {
        let start = Instant::now();
        let mut agent = new_agent(address, "comes and goes");
        next_burst(&mut agent);
        let connected = start.elapsed();
        check_values(&mut agent, &round_values(round));
        if round % 2 == 0 {
            agent.disconnect();
        } else {
            // Without a word, like a program that ends
            drop(agent);
        }
        println!("round {round}: first burst after {connected:.1?}, all done after {:.1?}", start.elapsed());
        assert!(start.elapsed() < LIMIT);
    }
    stop_brain(brain);
}

#[test]
fn the_brain_can_stop_and_start() {
    let address = free_address();
    let mut agent = new_agent(address, "stays");
    for round in 0..ROUNDS {
        let brain = start_brain(address);
        let start = Instant::now();
        while !matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }) {
            assert!(start.elapsed() < LIMIT, "round {round}: not connected again");
        }
        let connected = start.elapsed();
        check_values(&mut agent, &round_values(round));

        stop_brain(brain);
        let lost = loop {
            match agent.next_event(LIMIT) {
                AgentEvent::Lost(reason) => break reason,
                AgentEvent::Burst(_) => {}
                other => panic!("round {round}: {other:?} instead of the loss"),
            }
        };
        assert!(matches!(lost, LostReason::BrainStopping | LostReason::Silence | LostReason::RegistrationEnded));
        println!("round {round}: connected after {connected:.1?}, then lost because of {lost:?}");
    }
    agent.disconnect();
}

enum RelayCommand {
    /// Ends all connections, and takes no new ones
    Cut,
    Mend,
}

/// Passes everything on between the agent and the brain, until it is cut
struct Relay {
    address: SocketAddr,
    commands: mpsc::Sender<RelayCommand>,
    /// One for every command that was carried out
    done: mpsc::Receiver<()>,
}

impl Relay {
    fn start(brain: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (commands, received) = mpsc::channel();
        let (carried_out, done) = mpsc::channel();
        // Ends with the relay
        std::thread::spawn(move || {
            let mut is_cut = false;
            let mut streams: Vec<TcpStream> = Vec::new();
            loop {
                match received.recv_timeout(Duration::from_millis(1)) {
                    Ok(command) => {
                        is_cut = matches!(command, RelayCommand::Cut);
                        if is_cut {
                            for stream in streams.drain(..) {
                                let _ = stream.shutdown(Shutdown::Both);
                            }
                        }
                        let _ = carried_out.send(());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
                let Ok((agent, _)) = listener.accept() else { continue };
                // Dropping it closes it
                if is_cut {
                    continue;
                }
                agent.set_nonblocking(false).unwrap();
                let Ok(brain) = TcpStream::connect(brain) else { continue };
                streams.push(agent.try_clone().unwrap());
                streams.push(brain.try_clone().unwrap());
                pass_on(agent.try_clone().unwrap(), brain.try_clone().unwrap());
                pass_on(brain, agent);
            }
        });
        Self { address, commands, done }
    }

    fn cut(&self) {
        self.tell(RelayCommand::Cut);
    }

    fn mend(&self) {
        self.tell(RelayCommand::Mend);
    }

    fn tell(&self, command: RelayCommand) {
        self.commands.send(command).unwrap();
        self.done.recv().unwrap();
    }
}

/// On a thread of its own, until one of them ends
fn pass_on(mut from: TcpStream, mut to: TcpStream) {
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Both);
    });
}

#[test]
fn the_link_can_break_and_come_back() {
    let address = free_address();
    let brain = start_brain(address);
    let relay = Relay::start(address);
    let mut agent = new_agent(relay.address, "unlucky");
    next_burst(&mut agent);
    for round in 0..ROUNDS {
        check_values(&mut agent, &round_values(round));
        relay.cut();
        let start = Instant::now();
        while !matches!(agent.next_event(LIMIT), AgentEvent::Lost(LostReason::Silence)) {
            assert!(start.elapsed() < LIMIT, "round {round}: the loss was not noticed");
        }
        let noticed = start.elapsed();
        assert!(noticed < Duration::from_secs(1), "round {round}: only noticed after {noticed:?}");
        relay.mend();

        let start = Instant::now();
        loop {
            match agent.next_event(LIMIT) {
                AgentEvent::Burst(_) => break,
                _ => assert!(start.elapsed() < LIMIT, "round {round}: not connected again"),
            }
        }
        println!(
            "round {round}: noticed after {noticed:.1?}, connected again after {:.1?}",
            start.elapsed()
        );
    }
    agent.disconnect();
    stop_brain(brain);
}

/// The same through [`FeagiAgent::next_event_async`], on a runtime with one thread
#[test]
fn the_link_can_break_and_come_back_without_blocking() {
    let address = free_address();
    let brain = start_brain(address);
    let relay = Relay::start(address);
    let mut agent = new_agent(relay.address, "unlucky");
    agent.open_network().expect("the network");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        for round in 0..ROUNDS {
            let start = Instant::now();
            loop {
                match agent.next_event_async(LIMIT, tokio::time::sleep).await {
                    AgentEvent::Burst(_) => break,
                    _ => assert!(start.elapsed() < LIMIT, "round {round}: no burst"),
                }
            }
            // Sends from the runtime's thread
            agent.set_sensor(PROXIMITY, 0, 0, &[0.5]).expect("a value");
            assert!(agent.send().is_some(), "round {round}");

            relay.cut();
            let start = Instant::now();
            while !matches!(
                agent.next_event_async(LIMIT, tokio::time::sleep).await,
                AgentEvent::Lost(LostReason::Silence)
            ) {
                assert!(start.elapsed() < LIMIT, "round {round}: the loss was not noticed");
            }
            // Although each wait is far longer: the agent asked for a sleep that ends when the silence is long enough
            let noticed = start.elapsed();
            assert!(noticed < Duration::from_secs(1), "round {round}: only noticed after {noticed:?}");
            relay.mend();
        }
        // Without a word, on the runtime's thread
        drop(agent);
    });
    stop_brain(brain);
}

/// The same value again is confirmed as well, although nothing changed in it
#[test]
fn a_value_is_confirmed_without_blocking() {
    let address = free_address();
    let brain = start_brain(address);
    let mut agent = new_agent(address, "careful");
    agent.open_network().expect("the network");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        while !matches!(agent.next_event_async(LIMIT, tokio::time::sleep).await, AgentEvent::Burst(_)) {}
        for round in 0..ROUNDS {
            agent.set_sensor(PROXIMITY, 0, 0, &[0.5]).expect("a value");
            let report = agent.send_confirmed_async(LIMIT, tokio::time::sleep).await;
            assert!(
                report.as_ref().is_ok_and(|report| report.newest_sensor_frame.is_some()),
                "round {round}: {report:?}"
            );
        }
    });
    agent.disconnect();
    stop_brain(brain);
}

//endregion

//region Wrong messages

/// The brain's time, newly heard. Reads all that waits
fn time_now(connection: &Connection) -> u32 {
    while connection.read_next(|_, _| ()).expect("connected").is_some() {}
    let before = connection.brain_time_ms();
    let start = Instant::now();
    while connection.brain_time_ms() == before && start.elapsed() < Duration::from_secs(2) {
        connection.read_next(|_, _| ()).expect("connected");
        std::thread::sleep(Duration::from_millis(1));
    }
    connection.brain_time_ms()
}

fn sensor_frame(connection: &Connection, sequence: u32, area: u16, place: u32) -> Vec<u8> {
    let mut buffer = [0; 64];
    let mut writer = FrameWriter::new_sensor(
        &mut buffer,
        SensorHeader {
            session: connection.registration().session.get(),
            sequence,
            echo_ms: time_now(connection),
        },
    )
    .unwrap();
    writer.start_area(area).unwrap();
    writer.write_voxel(place, 1.0).unwrap();
    writer.finish().to_vec()
}

/// What the brain says about the next frame it refuses
fn next_refusal(connection: &Connection) -> Option<(u32, FrameError)> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        if let Some(refused @ Some(_)) = connection.read_next(|header, _| header.refused).expect("connected") {
            return refused;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[test]
fn wrong_messages_are_refused_and_harm_nothing() {
    let address = free_address();
    let brain = start_brain(address);
    let wrong = connection(address, "wrong", &[proximity(), count_motor()]).unwrap();
    let sensor_area = wrong.registration().areas.iter().position(|area| area.unit == 0).unwrap() as u16;
    let motor_area = wrong.registration().areas.iter().position(|area| area.unit == 1).unwrap() as u16;

    let right = sensor_frame(&wrong, 1, sensor_area, 0);
    let mut other_session = right.clone();
    other_session[4] ^= 1;
    for (frame, expected) in [
        (right[..right.len() - 1].to_vec(), FrameError::TooShort),
        (vec![0; 1_000_000], FrameError::TooLong),
        (b"not a frame".to_vec(), FrameError::WrongKind),
        (other_session, FrameError::WrongSession),
        (sensor_frame(&wrong, 1, 77, 0), FrameError::UnknownArea),
        (sensor_frame(&wrong, 1, motor_area, 0), FrameError::WrongDirection),
        (sensor_frame(&wrong, 1, sensor_area, DEPTH), FrameError::VoxelOutside),
    ] {
        wrong.send_sensor_frame(&frame);
        assert_eq!(next_refusal(&wrong).map(|(_, error)| error), Some(expected), "{} bytes", frame.len());
    }
    wrong.send_sensor_frame(&right);
    assert_eq!(next_refusal(&wrong), None, "the right one is still used");
    wrong.send_sensor_frame(&right);
    assert_eq!(next_refusal(&wrong), Some((1, FrameError::OldSequence)));

    // A node that never registered writes on every key there is
    let (mut foreign, ()) = ZenohWorkerBuilder::new(network(address), FeagiNodeFlags::new())
        .build_worker(&FeagiStdThreadSpawner, None)
        .unwrap();
    block_on_thread(async {
        let nodes = foreign.find_nodes(Duration::from_secs(2), 8).await.unwrap();
        let mut keys = vec![];
        let mut registration_keys = vec![];
        while let Ok(node) = FeagiChannelReceiver::async_recv(&nodes).await {
            let node = node.into_inner().unwrap().node_id;
            registration_keys.push(crate::feagi_agent_loop::keys::registration_key(node));
            keys.push(crate::feagi_agent_loop::keys::registration_key(node));
            keys.push(crate::feagi_agent_loop::keys::sensor_key(node, node));
        }
        let sender = foreign.get_sender().await.unwrap();
        for round in 0..200u32 {
            for key in &keys {
                sender.send(key, right.clone()).unwrap();
                sender.send(key, vec![round as u8; round as usize]).unwrap();
                let _ = foreign
                    .query(
                        key.as_str().to_owned(),
                        vec![round as u8 % 3; round as usize],
                        Duration::from_millis(100),
                        1,
                    )
                    .await
                    .unwrap();
            }
        }

        // Large ones as questions, as Zenoh itself drops data that takes too long to send. The second one is over the limit
        // of what a brain receives, so only the first one gets an answer
        for (size, is_answered) in [(20_000_000, true), (70_000_000, false)] {
            let mut answers = vec![];
            for key in &registration_keys {
                let replies = foreign
                    .query(key.as_str().to_owned(), vec![REGISTRATION_VERSION; size], Duration::from_secs(5), 4)
                    .await
                    .unwrap();
                while let Ok(item) = FeagiChannelReceiver::async_recv(&replies).await {
                    if let Some(ZenohQueryReply::Sample(sample)) = item.into_inner() {
                        answers.push(postcard::from_bytes::<AgentRegistrationReply>(&sample.payload).unwrap());
                    }
                }
            }
            let expected: &[_] = if is_answered {
                &[AgentRegistrationReply::Refused(RegistrationRefusal::Unreadable)]
            } else {
                &[]
            };
            assert_eq!(answers, expected, "{size} bytes");
        }
        foreign.stop().await.unwrap();
    });
    foreign.join().unwrap();

    wrong.close();
    let mut agent = new_agent(address, "right");
    next_burst(&mut agent);
    check_values(&mut agent, &round_values(0));
    agent.disconnect();
    stop_brain(brain);
}

#[test]
fn frames_without_motor_values_have_a_key_of_their_own() {
    let address = free_address();
    let brain = start_brain(address);
    let (mut observer, ()) = ZenohWorkerBuilder::new(network(address), FeagiNodeFlags::new())
        .build_worker(&FeagiStdThreadSpawner, None)
        .unwrap();
    let (motors, states) = block_on_thread(async {
        let motors = observer.declare_subscriber("feagi/*/agents/*/motors".to_owned(), 64).await.unwrap();
        (motors, observer.declare_subscriber("feagi/*/agents/*/motors/state".to_owned(), 64).await.unwrap())
    });
    let mut agent = new_agent(address, "keys");
    let (mut with_values, mut without) = (0, 0);
    let start = Instant::now();
    while with_values == 0 || without == 0 {
        assert!(start.elapsed() < LIMIT, "{with_values} with motor values, {without} without");
        next_burst(&mut agent);
        for (subscriber, has_values, count) in [(&motors, true, &mut with_values), (&states, false, &mut without)] {
            while let Ok(item) = subscriber.try_recv_ref() {
                let Some(sample) = &item.0 else { continue };
                let (header, _) = read_brain_frame(&sample.payload).unwrap();
                assert_eq!(header.has_motor_values, has_values);
                *count += 1;
            }
        }
    }
    // Only the brain says what a body has to do, so it passes on no motor frame of anybody else
    let (mut foreign, ()) = ZenohWorkerBuilder::new(network(address), FeagiNodeFlags::new())
        .build_worker(&FeagiStdThreadSpawner, None)
        .unwrap();
    block_on_thread(async {
        let sender = foreign.get_sender().await.unwrap();
        sender.send(&"feagi/x/agents/y/motors", vec![0]).unwrap();
        sender.send(&"feagi/x/agents/y/motors/state", vec![0]).unwrap();
        foreign.stop().await.unwrap();
    });
    foreign.join().unwrap();
    for _ in 0..50 {
        next_burst(&mut agent);
        while let Ok(item) = motors.try_recv_ref() {
            assert!(item.0.as_ref().is_none_or(|sample| sample.key != "feagi/x/agents/y/motors"));
        }
        while let Ok(item) = states.try_recv_ref() {
            assert!(item.0.as_ref().is_none_or(|sample| sample.key != "feagi/x/agents/y/motors/state"));
        }
    }
    agent.disconnect();
    let mut sensing = FeagiAgent::new(network(address), test_uuid("senses"), id("senses"), &[proximity()], SafeStop::LeftToController).unwrap();
    next_burst(&mut sensing);
    while motors.try_recv_ref().is_ok() {}
    next_burst(&mut sensing);
    assert!(motors.try_recv_ref().is_err(), "nothing for it on the key of motor commands");
    sensing.disconnect();
    block_on_thread(observer.stop()).unwrap();
    observer.join().unwrap();
    stop_brain(brain);
}

#[test]
fn registrations_that_do_not_fit_are_refused_with_the_reason() {
    let conflicts = |refusal: RegistrationRefusal| match refusal {
        RegistrationRefusal::SizeDiffers(list) => {
            assert!(list.0.iter().all(|conflict| conflict.cortical_id != [0; 8]));
            list.0
                .iter()
                .map(|conflict| (conflict.unit, conflict.area, conflict.asked, conflict.found))
                .collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    let address = free_address();
    let brain = start_brain(address);
    let refused = |units: &[CorticalUnitSpawnRequest]| match connection(address, "refused", units) {
        Err(ConnectionError::Refused(refusal)) => refusal,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted"),
    };
    let infrared = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared));
    assert_eq!(refused(&[proximity(), infrared]), RegistrationRefusal::AreaMissing { unit: 1, area: 0 });
    assert_eq!(
        refused(&[proximity().with_group(1)]),
        RegistrationRefusal::AreaMissing { unit: 0, area: 0 }
    );
    let shorter = proximity().with_channel_size(0, [1, 1, 10]).unwrap();
    assert_eq!(conflicts(refused(&[shorter])), [(0, 0, [1, 1, 10], [1, 1, DEPTH])]);
    let two_channels = proximity().with_channels(2.try_into().unwrap());
    assert_eq!(conflicts(refused(&[two_channels])), [(0, 0, [2, 1, DEPTH], [1, 1, DEPTH])]);
    let narrower_servo = count_motor().with_channel_size(0, [1, 1, 20]).unwrap();
    let both = conflicts(refused(&[shorter, narrower_servo]));
    assert_eq!(both[0], (0, 0, [1, 1, 10], [1, 1, DEPTH]));
    assert!(both.contains(&(1, 0, [1, 1, 20], [1, 1, DEPTH])), "{both:?}");
    assert_eq!(refused(&[]), RegistrationRefusal::NoUnits);
    stop_brain(brain);
}

//endregion

/// So two programs of one agent don't push each other out
#[test]
fn a_second_program_of_an_agent_is_refused_until_the_first_left() {
    let address = free_address();
    let brain = start_brain(address);
    let mut first = new_agent(address, "same");
    next_burst(&mut first);
    let mut second = new_agent(address, "same");
    let refused = second.next_event(LIMIT);
    assert!(matches!(refused, AgentEvent::NotConnected(ConnectionError::Refused(RegistrationRefusal::AgentElsewhere))), "{refused:?}");
    check_values(&mut first, &round_values(0));
    first.disconnect();
    // It asks again by itself
    let start = Instant::now();
    while !matches!(second.next_event(LIMIT), AgentEvent::Connected { .. }) {
        assert!(start.elapsed() < LIMIT, "still refused");
    }
    next_burst(&mut second);
    check_values(&mut second, &round_values(0));
    second.disconnect();
    stop_brain(brain);
}

/// Such as a robot arm and its copy in a simulator
#[test]
fn two_agents_get_the_same_motor_values() {
    let address = free_address();
    let brain = start_brain(address);
    let mut sensing = new_agent(address, "sensing");
    let mut watching = FeagiAgent::new(network(address), test_uuid("watching"), id("watching"), &[count_motor()], SafeStop::LeftToController).unwrap();
    next_burst(&mut sensing);
    next_burst(&mut watching);
    let value = &old_core_values()[0];
    sensing.set_sensor(PROXIMITY, 0, 0, &[value.sensor]).unwrap();
    sensing.send_confirmed(LIMIT).unwrap();
    let start = Instant::now();
    loop {
        next_burst(&mut sensing);
        next_burst(&mut watching);
        if motor_value(&sensing, MOTOR) == value.motor && motor_value(&watching, 0) == value.motor {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    sensing.disconnect();
    watching.disconnect();
    stop_brain(brain);
}

/// His agent's messages differ from ours, so neither brain side may get the other's
#[test]
fn the_two_registrations_have_addresses_of_their_own() {
    let brain = crate::feagi_interop::node::feagi_node_id::FeagiNodeID::from_id_bytes([1; 8]);
    let ours = crate::feagi_agent_loop::keys::registration_key(brain);
    assert_ne!(ours.as_str(), crate::feagi_pns::registration::registration_key(brain));
}
