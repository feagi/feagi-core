//! A brain server with one proximity sensor that moves one servo, for the example `simple_agent`. With
//! a file name it writes that genome instead, for any other brain server.
//!
//! cargo run --example sensor_to_motor_brain --features runtime_feagi_design_server,old-formats -- [genome file]

use std::process::ExitCode;
use core::net::AddrParseError;
use feagi_core::connectome::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use feagi_core::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_core::genome::data::genomes::file::{GenomeFileLoadError, GenomeFileSaveError};
use feagi_core::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_core::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_core::interop::transport::zenoh::zenoh_configuration::{ZenohConfigurationBuilder, ZenohConfigurationError};
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerLaunchError, DesignerBrainServerWorkerBuilder};
use feagi_core::runtimes::brain_server::request_network::{AdvertisedAddress, AdvertisedAddresses};

/// 30 bursts per second. Built in `src/runtimes/brain_server/tests/live_data/genome.rs`
const GENOME: &[u8] = include_bytes!("sensor_to_motor_brain.genome");

#[derive(Debug, thiserror::Error)]
enum ExampleError {
    #[error("The genome can't be written: {0}")]
    Genome(#[from] GenomeFileSaveError),
    #[error("The genome can't be read: {0}")]
    SavedGenome(#[from] GenomeFileLoadError),
    #[error("The file can't be written: {0}")]
    File(#[from] std::io::Error),
    #[error(transparent)]
    Address(#[from] AddrParseError),
    #[error(transparent)]
    Network(#[from] ZenohConfigurationError),
    #[error(transparent)]
    BrainServer(#[from] WorkerStartError<DesignerBrainServerLaunchError>),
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
    let genome = GenomeStorageLiteOrFull::<FeagiIndexQuantizationLegacy>::from_file_bytes(GENOME)?;
    if let Some(file) = std::env::args().nth(1) {
        std::fs::write(&file, genome.to_file_bytes()?)?;
        println!("Wrote {file}");
        return Ok(());
    }

    let rest_address: core::net::SocketAddr = "127.0.0.1:8000".parse()?;
    let zenoh_address: core::net::SocketAddr = "127.0.0.1:7446".parse()?;
    let mut zenoh_configuration = ZenohConfigurationBuilder::new();
    zenoh_configuration.set_ws_server_bind(zenoh_address);
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: rest_address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: true,
        zenoh_configuration: zenoh_configuration.build()?,
        advertised_addresses: AdvertisedAddresses {
            rest_api: Some(AdvertisedAddress { host: rest_address.ip().to_string(), port: rest_address.port() }),
            zenoh: Some(AdvertisedAddress { host: zenoh_address.ip().to_string(), port: zenoh_address.port() }),
        },
        initial_genome: genome,
        run_seed: 0,
        data_folder: None, built_in_genomes: Default::default(),
    };
    // Kept so that the brain server keeps running
    let (_brain_server, ()) = builder.build_worker(&FeagiStdThreadSpawner, ())?;
    println!("Running. Start the agent with: cargo run --example simple_agent --features zenoh");
    loop {
        std::thread::park();
    }
}
