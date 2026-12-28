//! A minimal agent with a proximity sensor and a servo; needs a brain with both, such as `cargo run --example sensor_to_motor_brain --features runtime_feagi_design_server,old-formats`.
//! Press Enter to let the brain move the simulated servo.
//! `cargo run --example simple_agent --features zenoh -- [brain address] [agent name]`

use std::process::ExitCode;
use core::net::AddrParseError;
use core::time::Duration;
use feagi::interop::transport::zenoh::zenoh_configuration::{ZenohConfigurationBuilder, ZenohConfigurationError};
use feagi::io_units::{CorticalUnitSpawnRequest, MotorUnit, RequestError, SensorUnit, Unit};
use feagi::pns::agent::{AgentEvent, FeagiAgent, FeagiAgentError};
use feagi::pns::motor_gate::SpeedLimit;
use feagi::pns::registration::{AgentUuidBytes, FeagiAgentIdentifier};
use feagi::pns::safe_stop::SafeStop;

const DEFAULT_BRAIN_ADDRESS: &str = "127.0.0.1:7446";
const DEFAULT_AGENT_NAME: &str = "simple_agent";
// The brain keeps this agent's areas by it. In your own agent, make your own once and keep it
const AGENT_UUID: &str = "3d5e8c1a-7b24-4f69-a0d3-95c2e4b718f6";
const DEPTH: u32 = 100;

// The places of the units in the list the agent is made with
const PROXIMITY: usize = 0;
const SERVO: usize = 1;

#[derive(Debug, thiserror::Error)]
enum ExampleError {
    #[error("The brain address can't be read: {0}. Write it like 127.0.0.1:7446")]
    Address(#[from] AddrParseError),
    #[error("{0}")]
    Name(String),
    #[error(transparent)]
    Network(#[from] ZenohConfigurationError),
    #[error(transparent)]
    Unit(#[from] RequestError),
    #[error(transparent)]
    Uuid(#[from] feagi::pns::registration::NotAnAgentUuid),
    #[error(transparent)]
    Agent(#[from] FeagiAgentError),
}

// Returning the error from `main` would print its Rust form, not its text
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), ExampleError> {
    let mut args = std::env::args().skip(1);
    let brain_address = args.next().unwrap_or_else(|| DEFAULT_BRAIN_ADDRESS.to_string()).parse()?;
    let agent_name = args.next().unwrap_or_else(|| DEFAULT_AGENT_NAME.to_string());

    let mut zenoh_config = ZenohConfigurationBuilder::new();
    zenoh_config.set_ws_client_target(brain_address);
    let units = [
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity)).with_channel_size(0, [1, 1, DEPTH])?,
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)).with_channel_size(0, [1, 1, DEPTH])?,
    ];
    let mut agent = FeagiAgent::new(
        zenoh_config.build()?,
        AgentUuidBytes::from_uuid_text(AGENT_UUID)?,
        FeagiAgentIdentifier::try_new(&agent_name).map_err(|error| ExampleError::Name(error.to_string()))?,
        &units,
        SafeStop::LeftToController,
    )?;

    // How fast the joint really moves, as a part of its range per second. The servo is then never given more
    agent
        .set_speed_limit(SERVO, 0, SpeedLimit::TopSpeed(0.25))
        .expect("0.25 is a top speed of this servo");
    // Without its brain for this long the body stops, and a pause or loss then needs a new permission
    agent.stop_without_brain(Duration::from_millis(500))?;

    // A person allows motion with Enter after every connect. With the stop timer also again after every pause or loss
    let (allow, allowed) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for _ in std::io::stdin().lines().map_while(Result::ok) {
            if allow.send(()).is_err() {
                break;
            }
        }
    });

    let mut step = 0u32;
    let mut said_not_connected = false;
    let mut last_refusal = String::new();
    let mut said_reading_refused = false;
    // The simulated servo is where it was last told to go, so that it isn't taken for a stuck one
    let mut position = 0.5;
    // Ctrl+C or a crash ends the program at once and runs nothing more. This servo is only a number, but a real
    // one keeps its last command, so its controller has to stop it then too
    let mut could_move = false;
    loop {
        let mut to_print = None;
        let mut just_lost = false;
        match agent.next_event(Duration::from_millis(20)) {
            AgentEvent::Nothing => {}
            AgentEvent::Connected { changed_motors, .. } => {
                said_not_connected = false;
                if !changed_motors.is_empty() {
                    let names: Vec<&str> = (0u8..)
                        .zip(&units)
                        .filter(|(place, _)| changed_motors.contains(*place))
                        .map(|(_, unit)| unit.unit().definition().name)
                        .collect();
                    println!("These motors changed. They may now move differently, so make sure the embodiment is safe before you allow movement: {}", names.join(", "));
                }
                println!("Connected. Press Enter to let the brain move the servo.");
            }
            // Said at every attempt, so it is printed for the first one only
            AgentEvent::NotConnected(error) => {
                last_refusal = error.to_string();
                if !said_not_connected {
                    said_not_connected = true;
                    println!("Not connected: {error}");
                }
            }
            AgentEvent::Paused => println!("The brain is paused."),
            // `SafeStop::LeftToController`: the library only reports this. The controller of a real body has to bring it to a
            // safe state here
            AgentEvent::Lost(_) => {
                just_lost = true;
                println!("The connection to the brain is lost. Check that the brain is still running.");
            }
            // Once per burst, so this is the pace of the brain
            AgentEvent::Burst(report) => {
                if let Some((frame, error)) = report.refused {
                    println!("The brain refused data frame {frame}: {error}");
                }
                let distance = 0.5 + 0.5 * (step as f32 / 30.0).sin();
                match agent.set_sensor(PROXIMITY, 0, 0, &[distance.clamp(0.0, 1.0)]) {
                    Ok(()) => {
                        agent.send();
                    }
                    Err(error) => println!("Sensor value not used: {error}"),
                }
                if step.is_multiple_of(30) {
                    to_print = Some((report.burst, distance));
                }
                step += 1;
            }
            _ => {}
        }
        // Another program has this agent's UUID, so it doesn't try again
        if agent.has_stopped_connecting() {
            println!("{last_refusal}");
            return Ok(());
        }
        // A real controller reports what its servo says, and writes what `read_servo` gives. On every pass, as no burst
        // comes in a pause. A refused reading is left out, and said once: ending here could leave a motor moving
        if let Err(error) = agent.report_position(SERVO, 0, position) {
            if !said_reading_refused {
                said_reading_refused = true;
                println!("Servo position not used: {error}");
            }
        }
        // Every press is taken at once, so that one made while no brain is there never allows motion later
        if allowed.try_iter().count() > 0 && !agent.allow_motion() {
            println!("The brain isn't ready yet or runs too slowly. Press Enter to try again.");
        }
        // Also when the stop timer runs out before any event says why
        let may_move = agent.may_move();
        if could_move && !may_move {
            println!("The brain can't move the servo now. Press Enter to allow it again.");
        }
        could_move = may_move;
        // Read on every pass: a limited servo read fewer than 20 times a second moves slower. None until the brain commands
        // the servo, and while motion isn't allowed or the brain is gone. A target is then approached step by step
        let servo = agent.read_servo(SERVO, 0).filter(|_| agent.is_connected());
        // On None, also without a brain, the simulated servo stops where it is. A real one has to be put in its safe state here
        if let Some(target) = servo {
            position = target;
        }
        if just_lost {
            println!("No brain: servo {servo:.2?}");
        }
        if let Some((burst, distance)) = to_print {
            println!("Burst {burst}: distance {distance:.2}, servo {servo:.2?}");
        }
    }
}
