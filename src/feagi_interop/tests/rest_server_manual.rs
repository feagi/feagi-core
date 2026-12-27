//! Manual test: runs the std REST server as a worker until stopped by hand.
//!
//! Run with:
//! `cargo test --features runtime_feagi_design_server,old-formats --lib feagi_interop::tests::rest_server_manual:: -- --ignored --nocapture`
//!
//! Press Enter to stop the server cleanly through the worker's `stop` and `join`, or Ctrl+C to end the
//! process. The server binds `127.0.0.1:8000`, the HTTP port Brain Visualizer uses by default.

#![cfg(all(feature = "std", feature = "rest_server"))]

use std::io::BufRead;
use std::net::SocketAddr;

use crate::basis::feagi_message::request::feagi_request_message_grouping::NNull;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use crate::feagi_interop::transport::rest::server::server_std::StdRestServerBuilder;

/// HTTP address Brain Visualizer connects to on launch.
const LISTEN_ADDRESS: &str = "127.0.0.1:8000";

/// Returns the fixed listen address used by this manual server.
fn listen_address() -> SocketAddr {
    LISTEN_ADDRESS.parse().expect("listen address is a socket address")
}

/// Prints the address and the routes enabled by the current features.
fn print_routes(address: SocketAddr) {
    println!("FEAGI REST server listening on http://{address}");
    #[cfg(feature = "rest_open_api")]
    println!("  OpenAPI document: http://{address}/api-docs/openapi.json");
    #[cfg(feature = "rest_swagger_ui")]
    println!("  Swagger UI:       http://{address}/swagger-ui/feagi-server.html");
    println!("Press Enter to stop the server, or Ctrl+C to end the process.");
}

/// Blocks until a line is entered. If stdin is closed, waits until the process is ended instead.
fn wait_for_enter() {
    let mut line = String::new();
    let bytes_read = std::io::stdin().lock().read_line(&mut line).unwrap_or(0);
    if bytes_read == 0 {
        println!("stdin is closed, waiting for Ctrl+C.");
        loop {
            std::thread::park();
        }
    }
}

#[test]
#[ignore = "manual: serves until stopped by hand"]
fn rest_server_runs_until_stopped_manually() {
    let address = listen_address();
    // A group with no categories, so only the predefined routes are served
    let (mut server, ()) = StdRestServerBuilder::<NNull>::new(address)
        .build_worker(&FeagiStdThreadSpawner, (NNull, ()))
        .expect("REST server failed to start");
    print_routes(address);

    wait_for_enter();

    println!("Stopping REST server...");
    block_on_thread(server.stop()).expect("REST server failed to acknowledge stopping");
    server.join().expect("REST server worker panicked");
    println!("REST server stopped.");
}
