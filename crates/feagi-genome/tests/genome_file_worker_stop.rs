#![cfg(feature = "std")]

mod common;

use common::FIQ;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_genome::genome_worker::genome_file_worker::GenomeFileWorkerBuilder;
use feagi_genome::genome_worker::genome_server::genome_copy::create_genome_copy_channels;
use std::sync::mpsc;
use std::time::Duration;

/// The server drops the requester of the file requests before it stops the file worker. The worker has to wait for that
/// `Stop`: one that ends by itself can miss it, and the server then waits forever
#[test]
fn the_file_worker_waits_for_stop_after_its_requesters_are_gone() {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let builder = GenomeFileWorkerBuilder::<FIQ>::new(None);
        let (requester, responder) = builder.spawn_related_channel_pairs();
        let (genome, _copies) = create_genome_copy_channels::<FIQ>();
        let (mut worker, ()) = builder
            .build_worker(&FeagiStdThreadSpawner, (responder, genome))
            .expect("the file worker starts");
        drop(requester);
        // Long enough for a worker that ends by itself to have ended
        std::thread::sleep(Duration::from_millis(200));
        let _ = done.send(block_on_thread(worker.stop()).map_err(|error| format!("{error:?}")));
    });
    let stopped = finished.recv_timeout(Duration::from_secs(10)).expect("stop returns");
    assert_eq!(stopped, Ok(()));
}
