//! The real designer brain server, started with a genome the engine refuses, as it needs more memory than the engine may use.
//! Calls get an error instead of waiting forever, the health check says so, and the server can be stopped

use super::ports;

use crate::runtimes::brain_server::designer_brain_server::DesignerBrainServerWorkerBuilder;
use core::time::Duration;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use ports::free_address;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::channel;
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;

/// 400 million neurons, which need about 12 GB. The engine may use 4 GB, and refuses before it takes any of it
const TOO_LARGE: [usize; 4] = [2000, 2000, 100, 1];

/// How long to wait for anything before the test fails. Only reached if something is broken
const WAIT_LIMIT: Duration = Duration::from_secs(20);

/// Sends one HTTP request, and gives the status and the body of the reply
fn get(address: SocketAddr, path: &str) -> (u16, String) {
    send(address, "GET", path, "")
}

fn send(address: SocketAddr, method: &str, path: &str, sent: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    stream.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{sent}",
        sent.len()
    )
    .unwrap();
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .unwrap_or_else(|error| panic!("no answer to {path}: {error}"));
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("response has a status line");
    (
        status,
        response.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default(),
    )
}

fn genome_with_an_area_that_is_too_large() -> GenomeStorageLiteOrFull<FIQ> {
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap());
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(
            GenomeObjectMetadata::new("Inner".to_string(), String::new()),
            Default::default(),
            root,
            BrainRegionIDBuilder::default(),
        )
        .unwrap();
    let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        FIQ,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
    >();
    generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
        DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(TOO_LARGE),
    );
    let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<
        NMNeurogenesisGeneratorTag<FIQ>,
    >(generator);
    let request = CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ());
    builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Too large".to_string(), String::new()),
            Default::default(),
            region,
            request,
        )
        .unwrap();
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

#[test]
fn a_genome_the_engine_refuses_gives_errors_instead_of_waiting_forever() {
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: true,
        zenoh_configuration: zenoh.build().unwrap(),
        advertised_addresses: Default::default(),
        initial_genome: genome_with_an_area_that_is_too_large(),
        run_seed: 0,
        data_folder: None, built_in_genomes: Default::default(),
    };
    let (mut brain, ()) = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts");

    let start = Instant::now();
    loop {
        let (status, health) = get(address, "/v1/system/health_check");
        assert_eq!(status, 200, "{health}");
        if health.contains("\"genome_state\":\"error\"") {
            break;
        }
        assert!(
            start.elapsed() < WAIT_LIMIT,
            "the health check never said that the genome failed: {health}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    for path in [
        "/v1/region/regions_members",
        "/v1/cortical_area/cortical_area_id_list",
        "/v1/burst_engine/burst_counter",
    ] {
        let (status, body) = get(address, path);
        println!("GET {path} {status} {body}");
        assert!(status == 409 && body.contains("\"NoGenome\""), "{path} answered {status}: {body}");
    }

    // A write of another category under a base path that another worker shares
    let (status, body) = send(address, "POST", "/v1/agent/manual_stimulation", r#"{"stimulation_payload":{}}"#);
    assert!(status == 409 && body.contains("\"NoGenome\""), "manual stimulation answered {status}: {body}");

    // On another thread, so that a stop that never ends fails the test instead of holding it up
    let (stopped, has_stopped) = channel();
    std::thread::spawn(move || {
        let result = block_on_thread(brain.stop()).is_ok() && brain.join().is_ok();
        let _ = stopped.send(result);
    });
    assert_eq!(has_stopped.recv_timeout(WAIT_LIMIT), Ok(true), "the brain server did not stop");
}
