//! A minimal agent with a proximity sensor and a servo; needs a brain with both, such as `cargo run --example sensor_to_motor_brain --features runtime_feagi_design_server,old-formats`.
//! `cargo run --example simple_agent --features zenoh -- [brain address] [agent name]`

use core::net::AddrParseError;
use core::time::Duration;
use feagi_core::interop::transport::zenoh::zenoh_configuration::{ZenohConfigurationBuilder, ZenohConfigurationError};
use feagi_core::io_units::{CorticalUnitSpawnRequest, MotorUnit, RequestError, SensorUnit, Unit};
use feagi_core::pns::agent::{AgentEvent, FeagiAgent, FeagiAgentError};
use feagi_core::pns::motor_gate::SpeedLimit;
use feagi_core::pns::registration::FeagiAgentIdentifier;
use feagi_core::pns::safe_stop::SafeStop;

const DEFAULT_BRAIN_ADDRESS: &str = "127.0.0.1:7446";
const DEFAULT_AGENT_NAME: &str = "simple_agent";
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
    Agent(#[from] FeagiAgentError),
}

fn main() -> Result<(), ExampleError> {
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
        FeagiAgentIdentifier::try_new(&agent_name).map_err(|error| ExampleError::Name(error.to_string()))?,
        &units,
        SafeStop::LeftToController,
    )?;

    // How fast the joint really moves, as a part of its range per second. The servo is then never given more
    agent
        .set_speed_limit(SERVO, 0, SpeedLimit::TopSpeed(0.25))
        .expect("0.25 is a top speed of this servo");

    let mut step = 0u32;
    loop {
        match agent.next_event(Duration::from_secs(1)) {
            AgentEvent::Nothing => {}
            AgentEvent::Connected => println!("Connected"),
            AgentEvent::NotConnected(error) => println!("Not connected: {error}"),
            AgentEvent::Paused => println!("The brain is paused"),
            // `SafeStop::LeftToController`: the library only reports this. The controller of a real robot has to bring it to a
            // safe state here
            AgentEvent::Lost(reason) => println!("Lost the brain: {reason:?}. The library moves no motor now, the controller has to act"),
            // Once per burst, so this is the pace of the brain
            AgentEvent::Burst(report) => {
                if let Some((frame, error)) = report.refused {
                    println!("The brain refused data frame {frame}: {error}");
                }
                let distance = 0.5 + 0.5 * (step as f32 / 30.0).sin();
                agent.set_sensor(PROXIMITY, 0, 0, &[distance.clamp(0.0, 1.0)])?;
                agent.send();
                // A real controller reports what its servo says, and writes what `read_servo` gives
                agent.report_position(SERVO, 0, 0.5).expect("0.5 is a position of this servo");
                if step.is_multiple_of(30) {
                    // None until the servo's position was given and the brain then commanded it. A target is then approached step by step
                    let servo = agent.read_servo(SERVO, 0);
                    println!("Burst {}: distance {distance:.2}, servo {servo:.2?}", report.burst);
                }
                step += 1;
            }
        }
    }
}
