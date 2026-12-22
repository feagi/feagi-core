//! The calls the old interface answered without doing anything, sent as it took them, to the real designer brain server
#![cfg(feature = "runtime_feagi_design_server")]

use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

type FIQ = FeagiIndexQuantizationLegacy;

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

/// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("response has a status line");
    let text = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim().to_string())
        .unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// The body of a refusal, as the old interface wrote it
fn refusal(code: u16, message: &str) -> Value {
    json!({"code": code, "message": message})
}

fn start_server() -> (DesignerBrainServerWorker, SocketAddr) {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    (brain, address)
}

#[test]
fn calls_that_did_nothing_answer_as_before() {
    let (_brain, address) = start_server();
    let done = |message: &str| json!({"message": message});
    let calls: Vec<(&str, &str, Option<Value>, Value)> = vec![
        ("GET", "/v1/connectome/cumulative_stats", None, json!({"total_bursts": 0})),
        ("GET", "/v1/connectome/validation", None, json!({"valid": true})),
        ("GET", "/v1/connectome/topology", None, json!({"layers": 0})),
        ("GET", "/v1/connectome/connectivity_matrix", None, json!({"matrix": []})),
        ("GET", "/v1/connectome/fire_queue/_power", None, json!({})),
        ("GET", "/v1/connectome/stats/cortical/cumulative/_power", None, json!({"total_fires": 0})),
        ("POST", "/v1/connectome/rebuild", None, done("Not yet implemented")),
        ("POST", "/v1/connectome/clear", None, done("Not yet implemented")),
        ("POST", "/v1/connectome/optimize", None, done("Not yet implemented")),
        ("POST", "/v1/genome/transform", None, done("Genome transformation not yet implemented")),
        ("POST", "/v1/genome/clone", None, done("Genome cloning not yet implemented")),
        ("POST", "/v1/genome/merge", None, done("Genome merging not yet implemented")),
        ("GET", "/v1/genome/diff?a=1&b=2", None, json!({"differences": []})),
        ("POST", "/v1/genome/export_format", None, done("Format export not yet implemented")),
        ("POST", "/v1/morphology/create", None, done("Morphology creation not yet implemented")),
        ("PUT", "/v1/morphology/update", None, done("Morphology update not yet implemented")),
        (
            "DELETE",
            "/v1/morphology/delete/abc",
            None,
            done("Morphology abc deletion not yet implemented"),
        ),
        (
            "POST",
            "/v1/cortical_mapping/batch_update",
            None,
            json!({"message": "Batch update not yet implemented", "updated_count": 0}),
        ),
        ("POST", "/v1/cortical_mapping/mapping", None, done("Not yet implemented")),
        ("PUT", "/v1/cortical_mapping/mapping", None, done("Not yet implemented")),
        (
            "GET",
            "/v1/evolution/status",
            None,
            json!({"active": false, "generation": 0, "population_size": 0}),
        ),
        (
            "POST",
            "/v1/evolution/config",
            Some(json!({"config": {"a": 1}})),
            done("Evolution configured successfully"),
        ),
        (
            "PUT",
            "/v1/neuroplasticity/plasticity_queue_depth",
            Some(json!({"depth": 3})),
            done("Plasticity queue depth set to 3"),
        ),
        (
            "POST",
            "/v1/neuroplasticity/configure",
            None,
            done("Neuroplasticity configuration updated"),
        ),
        (
            "POST",
            "/v1/neuroplasticity/enable/_power",
            None,
            done("Plasticity enabled for area _power"),
        ),
        (
            "POST",
            "/v1/neuroplasticity/disable/_power",
            None,
            done("Plasticity disabled for area _power"),
        ),
        (
            "POST",
            "/v1/training/shock",
            Some(json!({"shock": "x"})),
            done("Shock configured successfully"),
        ),
        ("POST", "/v1/training/shock/activate", None, done("Shock activated")),
        ("GET", "/v1/training/shock/options", None, json!({"options": []})),
        ("GET", "/v1/training/shock/status", None, json!({"active": false, "scenarios": []})),
        ("POST", "/v1/training/gameover", None, done("Game over processed")),
        ("GET", "/v1/training/brain_fitness", None, json!({"fitness": 0.0})),
        ("GET", "/v1/training/fitness_criteria", None, json!({"criteria": {}})),
        (
            "PUT",
            "/v1/training/fitness_criteria",
            None,
            done("Fitness criteria updated successfully"),
        ),
        ("POST", "/v1/training/fitness_criteria", None, done("Fitness criteria set")),
        ("GET", "/v1/training/fitness_stats", None, json!({"stats": {}})),
        ("PUT", "/v1/training/fitness_stats", None, done("Fitness stats updated")),
        ("DELETE", "/v1/training/fitness_stats", None, done("Fitness stats deleted")),
        ("DELETE", "/v1/training/reset_fitness_stats", None, done("Fitness stats reset")),
        ("GET", "/v1/training/training_report", None, json!({"report": {}})),
        ("GET", "/v1/training/status", None, json!({"active": false, "mode": "idle"})),
        ("GET", "/v1/training/stats", None, json!({"total_episodes": 0, "total_rewards": 0.0})),
        ("POST", "/v1/training/config", None, done("Training configured successfully")),
        ("GET", "/v1/agent/shared_mem", None, json!({})),
        ("GET", "/v1/cortical_area/visualization", None, json!({"enabled": true})),
        (
            "POST",
            "/v1/cortical_area/batch_operations",
            Some(json!([{"a": 1}])),
            json!({"processed": 0}),
        ),
        (
            "DELETE",
            "/v1/cortical_area/bulk_delete",
            Some(json!(["_power"])),
            json!({"deleted_count": 0}),
        ),
        ("GET", "/v1/cortical_area/mapping_restrictions?a=1", None, json!({})),
        ("POST", "/v1/cortical_area/mapping_restrictions", Some(json!({"a": "b"})), json!({})),
        ("POST", "/v1/cortical_area/mapping_restrictions_between_areas", Some(json!({})), json!({})),
        (
            "POST",
            "/v1/cortical_area/cortical_type_options",
            None,
            json!(["Sensory", "Motor", "Custom", "Memory"]),
        ),
        (
            "POST",
            "/v1/agent/configure",
            None,
            json!({"message": "Agent configuration updated", "status": "not_yet_implemented"}),
        ),
    ];
    for (method, path, body, reply) in calls {
        assert_eq!(call(address, method, path, body.as_ref()), (200, reply), "{method} {path}");
    }
    for (method, path) in [
        ("POST", "/v1/cortical_area/resize"),
        ("PUT", "/v1/cortical_area/coordinates_3d"),
        ("POST", "/v1/cortical_area/reposition"),
        ("PUT", "/v1/cortical_area/coord_3d"),
    ] {
        assert_eq!(call(address, method, path, Some(&json!({}))).0, 404, "{method} {path}");
    }

    for (path, message) in [
        ("/v1/training/shock", "Missing 'shock' field"),
        ("/v1/evolution/config", "Missing 'config' field"),
        (
            "/v1/training/reward/intensity",
            "Reward strength is each Reward modulator's magnitude_percent; update the modulator",
        ),
        (
            "/v1/training/punishment/intensity",
            "Punishment strength is each Reward modulator's magnitude_percent; update the modulator",
        ),
    ] {
        assert_eq!(
            call(address, "POST", path, (!path.ends_with("intensity")).then(|| json!({})).as_ref()),
            (400, refusal(400, message)),
            "{path}"
        );
    }
    for path in ["/v1/cortical_area/coord_2d", "/v1/cortical_area/suppress_cortical_visibility"] {
        assert_eq!(
            call(address, "PUT", path, Some(&json!({}))),
            (500, refusal(500, "Not yet implemented")),
            "{path}"
        );
    }
    assert_eq!(
        call(address, "POST", "/v1/feagi/genome/append", None),
        (500, refusal(500, "Not yet implemented"))
    );
}
