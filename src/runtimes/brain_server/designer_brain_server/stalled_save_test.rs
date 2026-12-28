//! The REST server stays free while a save stalls. The test stands in for the genome manager and holds back the copy of the
//! genome that the file worker asks for, until it lets it go

#[path = "../../../../tests/common/ports.rs"]
mod ports;

use super::*;
use ports::free_address;
use feagi_basis::parallelism::feagi_signal::signal_traits::FeagiSignalNotifier;
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_genome::genome_worker::genome_server::genome_copy::{GenomeCopy, GenomeCopyQuestion};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long anything in this test may take, so that a hang fails it
const LIMIT: Duration = Duration::from_secs(30);

fn request(address: SocketAddr, method: &'static str, path: &'static str, body: String) -> mpsc::Receiver<(u16, String)> {
    let (reply, replied) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let head = format!("{method} {path} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let status = text.split(' ').nth(1).unwrap().parse().unwrap();
        let _ = reply.send((status, text.split_once("\r\n\r\n").map_or(String::new(), |(_, body)| body.to_string())));
    });
    replied
}

#[test]
fn file_requests_leave_connections_free_while_a_save_stalls() {
    let folder = std::env::temp_dir().join(format!("feagi-stalled-save-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let address = free_address();
    let spawner = FeagiStdThreadSpawner;

    let (brain_summary_requester, _brain_summary_responder) = create_brain_summary_channels();
    let (genome_copy_requester, genome_copy_responder) = create_genome_copy_channels::<FIQ>();
    let manager = GenomeManagerWorkerBuilder::<FIQ>::with_genome(GenomeStorageLiteOrFull::Lite(essentials()));
    // Nothing here calls the genome manager, the system category or the agents, so their other ends only have to be there
    let (genome_manager_requesters, _genome_manager_responders) = manager.spawn_related_channel_pairs();
    let (old_call_requesters, _old_calls) = create_old_calls(&genome_manager_requesters);
    let (system_requester, system_responder) = SystemRequestCategory::spawn_alloc_requester_responser_pair(SYSTEM_REQUEST_QUEUE_LENGTH);
    let (agent_question_requesters, _agent_questions) = create_agent_question_channels();
    let (registration_requester, _registrations) = AgentRegistrationRequestCategory::spawn_alloc_requester_responser_pair(REGISTRATION_QUEUE_LENGTH);
    let (agent_numbers_requester, _agent_numbers_responder) = create_agent_numbers_channels();

    // No genome is loaded here, so the other ends of what a load needs only have to be there
    let neural_processor = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, Visualization, BurstEngine> {
        initial_target_frequency: TargetFrequency::new_from_frequency(INITIAL_BURST_FREQUENCY_HZ).unwrap(),
        initial_visualization_frequency: TargetFrequency::new_from_frequency(INITIAL_VISUALIZATION_FREQUENCY_HZ).unwrap(),
        engine_init_parameters: CPURayonBurstEngineInitParameters { run_seed: 0, ..Default::default() },
        neuron_io: None,
    };
    let (_, (connectome, _connectome_responder)) = neural_processor.spawn_related_channel_pairs();
    let (steps, _step_responder) = create_load_step_channels::<FIQ>();
    let (_gone_notifier, old_brain_gone) = FeagiSignalStdBackend::create_signal_pair::<()>();
    let (_access_notifier, brain_access) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
    let loading = GenomeLoading { steps, old_brain_gone, brain_access, connectome, built_in_genomes: BuiltInGenomes { barebones: None, essential: None } };

    let file_builder = GenomeFileWorkerBuilder::<FIQ, Uploads>::new(None);
    let ((genome_file_requester, genome_file_responder), (upload_requester, upload_responder)) = file_builder.spawn_related_channel_pairs();
    let (mut genome_files, ()) = file_builder.build_worker(&spawner, (genome_file_responder, upload_responder, genome_copy_requester, loading)).unwrap();

    // The genome manager would say that the brain runs, without which nothing is saved
    let (state_notifier, state_listener) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
    state_notifier.notify(BrainAccess::Running);

    let (network_requester, _network_responder) = NetworkRequestCategory::spawn_alloc_requester_responser_pair(SYSTEM_REQUEST_QUEUE_LENGTH);

    let configurables = (
        old_call_configurables(),
        (GenomeFileRequestCategory::EMPTY_CONFIGURABLES.unwrap(), UploadCategory::EMPTY_CONFIGURABLES.unwrap()),
        GenomeManagerConfigurables::without_configurables(),
        SystemRequestCategory::EMPTY_CONFIGURABLES.unwrap(),
        (RegisteredAgentsRequestCategory::EMPTY_CONFIGURABLES.unwrap(), AgentInputRequestCategory::EMPTY_CONFIGURABLES.unwrap()),
        AgentRegistrationRequestCategory::EMPTY_CONFIGURABLES.unwrap(),
        NetworkRequestCategory::EMPTY_CONFIGURABLES.unwrap(),
    );
    let (mut rest_server, ()) = StdRestServerBuilder::<RestGroup>::new(address)
        .with_forms(Forms::new(agent_question_requesters.0.clone()))
        .with_refusals(BrainRefusals::new(state_listener))
        .build_worker(&spawner, ((old_call_requesters, (genome_file_requester, upload_requester), genome_manager_requesters, system_requester, agent_question_requesters, registration_requester, network_requester), configurables))
        .unwrap();

    // Answers the health check as the brain server worker does
    let (health_done, stop_health) = mpsc::channel::<()>();
    let health = std::thread::spawn(move || {
        let mut health = HealthReporter::new(brain_summary_requester, agent_numbers_requester, std::time::SystemTime::now());
        while stop_health.try_recv() == Err(mpsc::TryRecvError::Empty) {
            let _ = block_on_thread(system_responder.try_process_next(async |request| system_response(&request, &mut health).await));
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    });

    let target = folder.join("released.genome");
    let save = serde_json::json!({ "file_path": target.to_str().unwrap() }).to_string();
    let saving = request(address, "POST", "/v1/genome/save", save);
    std::thread::sleep(Duration::from_millis(200));
    let waiting = request(address, "GET", "/v1/genome/download", String::new());
    std::thread::sleep(Duration::from_millis(200));

    // More than there are connections
    let more: Vec<_> = (0..8).map(|_| request(address, "GET", "/v1/genome/download", String::new())).collect();
    let start = Instant::now();
    let (status, reply) = request(address, "GET", "/v1/system/health_check", String::new()).recv_timeout(LIMIT).unwrap();
    assert_eq!(status, 200, "{reply}");
    assert!(start.elapsed() < Duration::from_secs(1), "health waited {:?}", start.elapsed());
    for refused in more {
        let (status, reply) = refused.recv_timeout(LIMIT).unwrap();
        assert!(status == 503 && reply.contains("FilesBusy"), "{status} {reply}");
    }
    assert!(saving.try_recv().is_err() && waiting.try_recv().is_err());

    // Lets the save go on, and then the download that waited behind it
    let start = Instant::now();
    let (mut saved, mut downloaded) = (None, None);
    while saved.is_none() || downloaded.is_none() {
        assert!(start.elapsed() < LIMIT, "saved {saved:?}, downloaded {}", downloaded.is_some());
        let _ = block_on_thread(genome_copy_responder.try_process_next(async |_: GenomeCopyQuestion| GenomeCopy { genome: Ok(GenomeStorageLiteOrFull::Lite(essentials())), left_out: Default::default() }));
        saved = saved.or_else(|| saving.try_recv().ok());
        downloaded = downloaded.or_else(|| waiting.try_recv().ok().map(|(status, _)| status));
        std::thread::sleep(IDLE_POLL_INTERVAL);
    }
    let (status, reply) = saved.unwrap();
    assert_eq!((status, downloaded), (200, Some(200)), "{reply}");
    assert!(target.is_file());

    drop(health_done);
    health.join().unwrap();
    block_on_thread(async {
        rest_server.stop().await.unwrap();
        genome_files.stop().await.unwrap();
    });
    std::fs::remove_dir_all(folder).unwrap();
}

fn essentials() -> feagi_genome::data::genomes::storage::GenomeStorageLite<FIQ> {
    GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap()).export_as_storage_genome_lite()
}
