//! A minimal agent: connects to a zenoh router over websocket, registers a camera with the first
//! brain it finds, then streams placeholder sensory data while printing any motor data received.
//!
//! cargo run -p feagi-pns --features std --example simple_agent -- [router address] [agent name]

use core::time::Duration;
use feagi_basis::parallelism::block_on_thread;
use feagi_genome::basis::cortical_unit::simple_vision::{VisionColorEncoding, CorticalUnitSimpleVisionParameters};
use feagi_genome::basis::cortical_unit::{CorticalUnitInitParametersEnum, CorticalUnitSpawnRequest};
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_pns::agent::FeagiAgentBuilder;
use feagi_pns::registration::FeagiAgentIdentifier;
use zenoh::Wait;

const DEFAULT_ROUTER_ADDRESS: &str = "127.0.0.1:7448";
const DEFAULT_AGENT_NAME: &str = "simple_agent";
const STREAM_DURATION: Duration = Duration::from_secs(10);
const STREAM_PERIOD: Duration = Duration::from_millis(100);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let router_address = args.next().unwrap_or_else(|| DEFAULT_ROUTER_ADDRESS.to_string()).parse()?;
    let agent_name = args.next().unwrap_or_else(|| DEFAULT_AGENT_NAME.to_string());

    let mut zenoh_config = ZenohConfigurationBuilder::new();
    zenoh_config.set_ws_client_target(router_address);
    let mut agent = FeagiAgentBuilder::new(zenoh_config.build()?, FeagiAgentIdentifier::try_new(&agent_name)?).build()?;
    println!("Connected to {router_address} as agent '{agent_name}'");

    block_on_thread(async {
        let brain = agent.find_first_brain(Duration::from_secs(3)).await?;
        println!("Found brain, registering");

        let camera = CorticalUnitSpawnRequest::new(
            1,
            CorticalUnitInitParametersEnum::SimpleVision(CorticalUnitSimpleVisionParameters::new(64, 64, VisionColorEncoding::RGB)),
        );
        let response = agent.register(brain, vec![camera], Duration::from_secs(5)).await?;
        println!("Registered. Sensory keys: {:?}", response.sensory_publish.iter().map(|s| &s.key).collect::<Vec<_>>());
        println!("Registered. Motor keys: {:?}", response.motor_subscribe.iter().map(|s| &s.key).collect::<Vec<_>>());

        let mut publishers = Vec::new();
        for stream in &response.sensory_publish {
            publishers.push(agent.declare_sensory_publisher(stream).await?);
        }
        let mut motor_receivers = Vec::new();
        for stream in &response.motor_subscribe {
            motor_receivers.push(agent.subscribe_motor(stream, 16).await?);
        }

        let start = std::time::Instant::now();
        let mut frame: u32 = 0;
        while start.elapsed() < STREAM_DURATION {
            for publisher in &publishers {
                publisher.put(frame.to_le_bytes().to_vec()).wait().map_err(|error| -> Box<dyn std::error::Error> { error })?;
            }
            for receiver in &motor_receivers {
                while let Ok(item) = receiver.try_recv() {
                    if let Some(sample) = item.into_inner() {
                        println!("Motor data on {}: {} bytes", sample.key, sample.payload.len());
                    }
                }
            }
            frame += 1;
            std::thread::sleep(STREAM_PERIOD);
        }

        agent.stop().await?;
        println!("Stopped");
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}
