//! Launches the designer brain server (the genome manager, a REST server serving its and the
//! system request categories, and a zenoh websocket server announcing it) and keeps it running
//! until the process is ended with Ctrl+C.
//!
//! Run with:
//! `cargo run --example designer_brain_server --features runtime_feagi_design_server,old-formats`

use std::process::ExitCode;
use std::net::SocketAddr;

use feagi_core::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_core::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_core::feagi_basis::target_frequency::TargetFrequency;
use feagi_core::genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_core::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_core::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_core::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_core::runtimes::brain_server::designer_brain_server::DesignerBrainServerWorkerBuilder;
use feagi_core::runtimes::brain_server::request_network::{AdvertisedAddress, AdvertisedAddresses};

/// HTTP address Brain Visualizer connects to on launch
const REST_SERVER_ADDRESS: &str = "127.0.0.1:8000";

/// Address other nodes connect to the brain server's zenoh websocket on
const ZENOH_WS_SERVER_ADDRESS: &str = "127.0.0.1:7446";

/// The burst frequency the starting genome asks for
const GENOME_BURST_FREQUENCY_HZ: f64 = 30.0;

/// Decides everything left to chance, so every start runs the same
const RUN_SEED: u64 = 0;

fn main() -> ExitCode {
    let address: SocketAddr = REST_SERVER_ADDRESS.parse().expect("REST server address is a socket address");
    let zenoh_address: SocketAddr = ZENOH_WS_SERVER_ADDRESS.parse().expect("zenoh websocket address is a socket address");

    let mut zenoh_configuration = ZenohConfigurationBuilder::new();
    zenoh_configuration.set_ws_server_bind(zenoh_address);
    let zenoh_configuration = zenoh_configuration.build().expect("a websocket server is enabled");

    let genome_frequency = TargetFrequency::new_from_frequency(GENOME_BURST_FREQUENCY_HZ).expect("genome burst frequency is valid");
    let initial_genome = GenomeStorageLiteOrFull::Lite(GenomeBuilder::init_essentials_genome(genome_frequency).export_as_storage_genome_lite());

    // It listens on this computer only, so others reach it where it listens
    let advertised_addresses = AdvertisedAddresses {
        rest_api: Some(AdvertisedAddress { host: address.ip().to_string(), port: address.port() }),
        zenoh: Some(AdvertisedAddress { host: zenoh_address.ip().to_string(), port: zenoh_address.port() }),
    };

    let builder = DesignerBrainServerWorkerBuilder { advertised_addresses, rest_server_socket: address, rest_web_page_access: WebPageAccess::default(), zenoh_configuration, initial_genome, run_seed: RUN_SEED, auto_create_missing_cortical_areas: true, data_folder: None, built_in_genomes: Default::default() };
    // Kept so the brain server keeps running. It is never stopped, Ctrl+C ends the process
    let _brain_server = match builder.build_worker(&FeagiStdThreadSpawner, ()) {
        Ok(brain_server) => brain_server,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };

    println!("FEAGI designer brain server running");
    println!("  REST server:      http://{address}");
    println!("  OpenAPI document: http://{address}/api-docs/openapi.json");
    println!("  Swagger UI:       http://{address}/swagger-ui/feagi-server.html");
    println!("  Zenoh websocket:  ws/{zenoh_address}");
    println!("Press Ctrl+C to end the process.");

    loop {
        std::thread::park();
    }
}
