//! The eight calls about modulators over HTTP, in the form Brain Visualizer and feagi-mcp send them, while the bursts of a real brain run
#![cfg(feature = "runtime_feagi_design_server")]

use core::time::Duration;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::DesignerBrainServerWorkerBuilder;
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::genome_load::GenomeGate;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Instant;

/// Its own gate for each server, kept for as long as the tests run
fn new_gate() -> &'static GenomeGate {
    &vec![GenomeGate::new()].leak()[0]
}

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

struct Brain(SocketAddr);

impl Brain {
    /// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut stream = TcpStream::connect(self.0).expect("server accepts connections");
        let body = body.map(|body| body.to_string()).unwrap_or_default();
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

    fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, reply) = self.call(method, path, body);
        assert_eq!(status, 200, "{method} {path}: {reply}");
        reply
    }

    fn refused(&self, method: &str, path: &str, body: Option<Value>) -> (u16, String) {
        let (status, reply) = self.call(method, path, body);
        // A request that could not be read is answered with text, a refusal with the old interface's body
        if let Some(text) = reply.as_str() {
            return (status, text.to_string());
        }
        assert!(status >= 400 && reply["code"] == json!(status), "{method} {path}: {status} {reply}");
        (status, reply["message"].as_str().expect("a message").to_string())
    }

    fn modulators(&self) -> Value {
        self.ok("GET", "/v1/modulator/modulators", None)
    }

    fn areas(&self) -> Value {
        self.ok("GET", "/v1/cortical_area/cortical_area/geometry", None)
    }

    fn bursts(&self) -> u64 {
        let (_, body) = self.call("GET", "/v1/burst_engine/burst_counter", None);
        body.as_u64().unwrap_or(0)
    }

    fn wait_for_bursts(&self) {
        let (before, start) = (self.bursts(), Instant::now());
        while self.bursts() < before + 3 {
            assert!(start.elapsed() < Duration::from_secs(60), "the bursts stand still");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// The body Brain Visualizer sends, with these changes
fn settings(changes: Value) -> Value {
    let mut settings = json!({"type": "synaptic.gate", "magnitude_percent": 100.0, "effect_duration_bursts": 3, "rest_bursts": 0, "graded": false});
    for (key, value) in changes.as_object().unwrap() {
        settings[key] = value.clone();
    }
    settings
}

#[test]
fn modulators_are_made_changed_renamed_used_and_deleted_over_http_while_bursts_run() {
    let genome = GenomeBuilder::<FeagiIndexQuantizationLegacy>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap());
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome.export_as_storage_genome_lite()),
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
        genome_gate: new_gate(),
    };
    let (mut server, ()) = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts");
    let brain = Brain(address);
    brain.wait_for_bursts();

    let types = brain.ok("GET", "/v1/modulator/types", None);
    assert_eq!((types.as_array().unwrap().len(), &types[5]), (10, &json!("synaptic.gate")));
    assert_eq!(brain.modulators(), json!({}));

    // Made as Brain Visualizer does it, with the name in the URL. It gets an area of its own
    let areas_before = brain.areas();
    let made = brain.ok("POST", "/v1/modulator/modulator?modulator_id=My%20gate%2F1", Some(settings(json!({}))));
    let driver = made["driver_cortical_id"].as_str().unwrap().to_string();
    assert_eq!(made, settings(json!({"driver_cortical_id": driver})));
    assert_eq!(brain.modulators(), json!({"My gate/1": made}));
    assert_eq!(brain.ok("GET", "/v1/modulator/modulator/My%20gate%2F1", None), made);
    let areas = brain.areas();
    assert_eq!((&areas[&driver]["cortical_name"], areas_before.get(&driver)), (&json!("My gate/1"), None));

    // On an area that exists, graded, with the name in the body
    let area_named = |name: &str| {
        areas
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, area)| area["cortical_name"] == name)
            .unwrap()
            .0
            .clone()
    };
    let marco = area_named("Marco");
    let graded =
        json!({"type": "synaptic.reward", "magnitude_percent": 0.1, "graded": true, "full_scale_potential": 2.5, "driver_cortical_id": marco});
    let mut with_name = settings(graded.clone());
    with_name["modulator_id"] = json!("Treat");
    assert_eq!(brain.ok("POST", "/v1/modulator/modulator", Some(with_name)), settings(graded));
    brain.wait_for_bursts();

    // Everything that is refused, by name, and what it leaves
    let before = (brain.modulators(), brain.areas());
    let post = "/v1/modulator/modulator?modulator_id=New";
    let cases = [
        (
            "/v1/modulator/modulator?modulator_id=Treat",
            json!({}),
            (409, "Another modulator has that name"),
        ),
        ("/v1/modulator/modulator?modulator_id=%20", json!({}), (400, "The name is blank")),
        (post, json!({"type": "synaptic.gates"}), (400, "type is none of the known ones")),
        (
            post,
            json!({"type": "memory.forget"}),
            (400, "memory.capture and memory.forget don't exist in this core yet"),
        ),
        (
            post,
            json!({"recency_window_bursts": 5}),
            (
                400,
                "recency_window_bursts is for memory.forget only, which doesn't exist in this core yet",
            ),
        ),
        (
            post,
            json!({"magnitude_percent": -100.5}),
            (400, "magnitude_percent must be a number of at least -100, and above 0 for memory.freeze"),
        ),
        (
            post,
            json!({"type": "memory.freeze", "magnitude_percent": 0}),
            (400, "magnitude_percent must be a number of at least -100, and above 0 for memory.freeze"),
        ),
        (
            post,
            json!({"effect_duration_bursts": 0}),
            (400, "effect_duration_bursts must be at least 1"),
        ),
        (
            post,
            json!({"graded": true}),
            (400, "A graded modulator needs a full_scale_potential above 0"),
        ),
        (
            post,
            json!({"driver_cortical_id": marco}),
            (409, "The area of driver_cortical_id starts another modulator"),
        ),
        (
            post,
            json!({"driver_cortical_id": driver}),
            (409, "The area of driver_cortical_id starts another modulator"),
        ),
    ];
    for (path, changes, error) in cases {
        assert_eq!(
            brain.refused("POST", path, Some(settings(changes.clone()))),
            (error.0, error.1.to_string()),
            "{changes}"
        );
    }
    // The name twice, and none
    brain.refused("POST", post, Some(settings(json!({"modulator_id": "Other"}))));
    brain.refused("POST", "/v1/modulator/modulator", Some(settings(json!({}))));
    assert_eq!((brain.modulators(), brain.areas()), before);

    // Used by a connection, and by an area
    let polo = area_named("Polo");
    let rules = json!({"src_cortical_area": marco, "dst_cortical_area": polo});
    let mut rules = brain.ok("POST", "/v1/cortical_mapping/mapping_properties", Some(rules));
    rules[0]["modulators"] = json!(["My gate/1"]);
    let edit = json!({"src_cortical_area": marco, "dst_cortical_area": polo, "mapping_string": rules});
    brain.ok("PUT", "/v1/cortical_mapping/mapping_properties", Some(edit.clone()));
    let usage = brain.ok("GET", "/v1/modulator/usage/My%20gate%2F1", None);
    assert_eq!(usage, json!({"areas": [], "mappings": [{"src": marco, "dst": polo}]}));
    let connection = json!({"src_cortical_area": marco, "dst_cortical_area": polo});
    brain.ok(
        "POST",
        "/v1/modulator/modulator?modulator_id=Alert",
        Some(settings(json!({"type": "neuro.firing_threshold"}))),
    );
    brain.ok(
        "PUT",
        "/v1/cortical_area/cortical_area",
        Some(json!({"cortical_id": polo, "modulators": ["Alert"]})),
    );
    assert_eq!(
        brain.ok("GET", "/v1/modulator/usage/Alert", None),
        json!({"areas": [polo], "mappings": []})
    );

    // Changed as Brain Visualizer does it, without the driver, and with what was read. What uses it goes on using it under the new name
    let rename = json!({"old_modulator_id": "My gate/1", "new_modulator_id": " Door "});
    assert_eq!(brain.ok("PUT", "/v1/modulator/rename", Some(rename.clone())), json!(""));
    assert_eq!(
        brain.refused("PUT", "/v1/modulator/rename", Some(rename)),
        (404, "No modulator has the old name".to_string())
    );
    let taken = json!({"old_modulator_id": "Alert", "new_modulator_id": "Door"});
    assert_eq!(
        brain.refused("PUT", "/v1/modulator/rename", Some(taken)),
        (409, "A modulator has the new name already".to_string())
    );
    let read = brain.ok("POST", "/v1/cortical_mapping/mapping_properties", Some(connection.clone()));
    assert_eq!(read[0]["modulators"], json!(["Door"]));
    let door = "/v1/modulator/modulator?modulator_id=Door";
    let changed = brain.ok("PUT", door, Some(settings(json!({"magnitude_percent": 50.0}))));
    assert_eq!(changed, settings(json!({"magnitude_percent": 50.0, "driver_cortical_id": driver})));
    assert_eq!(brain.ok("PUT", door, Some(changed.clone())), changed);
    let in_use = json!({"users": 1, "first_user": connection});
    assert_eq!(
        brain.refused("PUT", door, Some(settings(json!({"type": "synaptic.reward"})))),
        (409, "The type can't change while 1 areas or connections use the modulator".to_string())
    );
    assert_eq!(
        brain.refused("PUT", door, Some(settings(json!({"driver_cortical_id": polo})))),
        (
            400,
            "The modulator has a driver, which can't be another one. Make a new modulator".to_string()
        )
    );
    assert_eq!(
        brain.refused("PUT", "/v1/modulator/modulator?modulator_id=Nobody", Some(settings(json!({})))),
        (404, "No modulator has that name".to_string())
    );

    // In use it can't be deleted, whatever feagi-mcp sends along
    for force in ["false", "true"] {
        let reply = brain.refused("DELETE", &format!("{door}&force={force}"), None);
        assert_eq!(
            reply,
            (409, "1 areas or connections use the modulator. Take it off them first".to_string())
        );
    }

    // Its area can go at any time. Then the modulator has none, until it gets another one
    brain.ok("DELETE", "/v1/cortical_area/cortical_area", Some(json!({"cortical_id": marco})));
    let treat = "/v1/modulator/modulator?modulator_id=Treat";
    assert_eq!(brain.ok("GET", "/v1/modulator/modulator/Treat", None).get("driver_cortical_id"), None);
    let reward = json!({"type": "synaptic.reward", "driver_cortical_id": polo});
    assert_eq!(brain.ok("PUT", treat, Some(settings(reward)))["driver_cortical_id"], json!(polo));

    // Every call reads the URL beside a body, not only those about modulators. What a call doesn't know is refused by name from there too
    let edit = "/v1/cortical_area/cortical_area?cortical_id=";
    brain.ok(
        "PUT",
        &format!("{edit}{}", polo.replace('+', "%2B")),
        Some(json!({"cortical_name": "Polo 2"})),
    );
    assert_eq!(brain.areas()[&polo]["cortical_name"], "Polo 2");
    let both = json!({"cortical_id": polo, "cortical_name": "Polo 3"});
    brain.refused("PUT", &format!("{edit}{}", polo.replace('+', "%2B")), Some(both.clone()));
    let unknown = brain.refused("PUT", "/v1/cortical_area/cortical_area?nonsense=1", Some(both));
    assert!(unknown.1.contains("nonsense"), "{unknown:?}");
    assert_eq!(brain.areas()[&polo]["cortical_name"], "Polo 2");

    // Marco took its connection along, so nothing uses the gate any more. Its own area goes with it, and Polo stays
    for path in [format!("{door}&force=false"), treat.to_string()] {
        brain.ok("DELETE", &path, None);
        assert_eq!(brain.refused("DELETE", &path, None), (404, "No modulator has that name".to_string()));
    }
    assert_eq!(brain.modulators().as_object().unwrap().keys().collect::<Vec<_>>(), ["Alert"]);
    let areas = brain.areas();
    assert!(areas.get(&driver).is_none() && areas.get(&polo).is_some());
    assert_eq!(
        brain.refused("GET", "/v1/modulator/usage/Door", None),
        (404, "No modulator has that name".to_string())
    );
    assert_eq!(
        brain.refused("GET", "/v1/modulator/modulator/Door", None),
        (404, "No modulator has that name".to_string())
    );
    brain.wait_for_bursts();

    block_on_thread(server.stop()).expect("the server stops");
    server.join().expect("no panic");
}
