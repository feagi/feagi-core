//! The ports of brain regions and the board rule, over HTTP against the real designer brain server. Rewritten from the region tests of the
//! old core
#![cfg(feature = "runtime_feagi_design_server")]

#[path = "common/ports.rs"]
mod ports;

use feagi_core::connectome::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_core::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_core::feagi_basis::target_frequency::TargetFrequency;
use feagi_core::genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_core::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_core::genome::genome_worker::genome_load::BuiltInGenomes;
use feagi_core::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_core::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use ports::free_address;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

type FIQ = FeagiIndexQuantizationLegacy;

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

/// The server and its address
fn start_server() -> (DesignerBrainServerWorker, SocketAddr) {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    // For the test that replaces the brain
    let built_in = GenomeStorageLiteOrFull::Lite(GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap()
        .leak();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: true,
        zenoh_configuration: zenoh.build().unwrap(),
        advertised_addresses: Default::default(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
        data_folder: None,
        built_in_genomes: BuiltInGenomes {
            barebones: Some(built_in),
            essential: None,
        },
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    (brain, address)
}

const UNKNOWN_AREA: &str = "Y3Vua25vd24=";
const POWER: &str = "X19fcG93ZXI=";

struct Brain {
    _server: DesignerBrainServerWorker,
    address: SocketAddr,
    root: String,
}

impl Brain {
    fn start() -> Self {
        let (server, address) = start_server();
        let (status, members) = call(address, "GET", "/v1/region/regions_members", None);
        assert_eq!(status, 200, "{members}");
        let root = members
            .as_object()
            .and_then(|regions| regions.iter().find(|(_, region)| region["parent_region_id"].is_null()))
            .map(|(id, _)| id.clone())
            .expect("a root region");
        Self {
            _server: server,
            address,
            root,
        }
    }

    /// The violations the genome had before the test made any: the essentials genome has one. Found by moving an area that
    /// nothing connects to, so the moves of the tests can say that they added none
    fn violations_of_the_file(&self, moved: &str, region: &str) -> Value {
        let body = json!({"cortical_area_id": moved, "region_id": region});
        let (status, reply) = call(self.address, "PUT", "/v1/region/change_cortical_area_region", Some(&body));
        assert_eq!(status, 200, "{reply}");
        let violations = &reply["violations"];
        assert!(
            violations
                .as_array()
                .is_some_and(|list| list.iter().all(|violation| violation["source_area"] == POWER)),
            "{reply}"
        );
        violations.clone()
    }

    fn members(&self) -> Value {
        let (status, body) = call(self.address, "GET", "/v1/region/regions_members", None);
        assert_eq!(status, 200, "{body}");
        body
    }

    fn make_region(&self, title: &str, parent: &str) -> String {
        let body = json!({"title": title, "parent_region_id": parent, "coordinates_2d": [0, 0], "coordinates_3d": [0, 0, 0]});
        let (status, made) = call(self.address, "POST", "/v1/region/region", Some(&body));
        assert_eq!(status, 200, "{made}");
        made["region_id"].as_str().unwrap().to_string()
    }

    fn make_area(&self, name: &str, region: &str, place: i32) -> String {
        let body = json!({"cortical_name": name, "cortical_dimensions": [1, 1, 1], "coordinates_3d": [0, place, 0], "brain_region_id": region});
        let (status, made) = call(self.address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&body));
        assert_eq!(status, 200, "{made}");
        made["cortical_id"].as_str().unwrap().to_string()
    }

    fn make_memory(&self, name: &str, region: &str, place: i32) -> String {
        let body = json!({"cortical_name": name, "cortical_dimensions": [1, 1, 1], "coordinates_3d": [0, place, 0], "brain_region_id": region, "sub_group_id": "memory"});
        let (status, made) = call(self.address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&body));
        assert_eq!(status, 200, "{made}");
        made["cortical_id"].as_str().unwrap().to_string()
    }

    fn put_region(&self, region: &str, mut body: Value) -> (u16, Value) {
        body["region_id"] = json!(region);
        call(self.address, "PUT", "/v1/region/region", Some(&body))
    }

    fn map(&self, source: &str, destination: &str, rules: Value) -> (u16, Value) {
        let body = json!({"src_cortical_area": source, "dst_cortical_area": destination, "mapping_string": rules});
        call(self.address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body))
    }

    fn area_count(&self) -> usize {
        let (status, body) = call(self.address, "GET", "/v1/cortical_area/cortical_area_id_list", None);
        assert_eq!(status, 200, "{body}");
        let list = body.get("cortical_ids").unwrap_or(&body);
        list.as_array().expect("a list of areas").len()
    }
}

fn rule(morphology: &str) -> Value {
    json!([{"morphology_id": morphology, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false}])
}

fn learned_rule() -> Value {
    json!([{"morphology_id": "associative_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true,
        "plasticity_constant": 1, "ltp_multiplier": 1, "ltd_multiplier": 1, "plasticity_window": 3}])
}

fn has(list: &Value, item: &str) -> bool {
    list.as_array().is_some_and(|list| list.contains(&json!(item)))
}

fn crossing(source: &str, destination: &str, end: &str, region: &str) -> String {
    format!("Rejected: it would add mappings that cross a brain region edge without going through its ports: {source} -> {destination}: {end} of brain region {region}")
}

/// Root holds `Outer` (areas a, c; child `Inner` with area exp) and `Sibling` (area b)
struct Board {
    brain: Brain,
    outer: String,
    inner: String,
    sibling: String,
    a: String,
    c: String,
    exp: String,
    b: String,
}

fn build_board() -> Board {
    let brain = Brain::start();
    let outer = brain.make_region("Outer", &brain.root);
    let inner = brain.make_region("Inner", &outer);
    let sibling = brain.make_region("Sibling", &brain.root);
    let a = brain.make_area("a", &outer, 100);
    let c = brain.make_area("c", &outer, 110);
    let exp = brain.make_area("exp", &inner, 120);
    let b = brain.make_area("b", &sibling, 130);
    Board {
        brain,
        outer,
        inner,
        sibling,
        a,
        c,
        exp,
        b,
    }
}

#[cfg(feature = "old-formats")]
#[test]
fn regions_members_returns_exported_ports_and_reads_port_encoding_through() {
    let board = build_board();
    let Board {
        brain,
        outer,
        inner,
        sibling,
        exp,
        ..
    } = &board;
    let entry = json!({"kind": "Boolean", "signed": false, "frame": null, "positioning": null});
    let (status, body) = brain.put_region(inner, json!({"designated_outputs": [exp], "port_encoding": {exp: entry}}));
    assert_eq!(status, 200, "{body}");
    // Outer exports the child's port: a non-member entry owned by a direct child
    let (status, body) = brain.put_region(outer, json!({"designated_outputs": [exp]}));
    assert_eq!(status, 200, "{body}");

    let members = brain.members();
    assert_eq!(members[outer]["designated_outputs"], json!([exp]));
    assert_eq!(members[inner]["designated_outputs"], json!([exp]));
    let outer_entry = &members[outer]["port_encoding"][exp];
    assert_eq!(outer_entry["kind"], json!("Boolean"), "{members}");
    assert_eq!(outer_entry["source"], json!("author"));
    assert_eq!(members[outer]["classifier_circuit"], json!(false));
    let (status, read) = call(brain.address, "GET", &format!("/v1/region/region/{outer}"), None);
    assert_eq!((status, &read["port_encoding"]), (200, &members[outer]["port_encoding"]), "{read}");

    // A type for an exported port is stated on the region that owns it
    let (status, body) = brain.put_region(outer, json!({"port_encoding": {exp: {"kind": "Misc"}}}));
    assert_eq!(
        (status, body["message"].as_str().unwrap()),
        (
            409,
            "Cannot set port_encoding for area exp: it is an exported port of brain region Outer; set it on the child region that owns it"
        )
    );

    // An id no direct child has as a port is refused
    let (status, body) = brain.put_region(sibling, json!({"designated_outputs": [exp]}));
    assert_eq!(
        (status, body["message"].as_str().unwrap()),
        (
            409,
            "Designated area exp is neither in brain region Sibling nor an output port of one of its direct child regions"
        )
    );
}

#[cfg(feature = "old-formats")]
#[test]
fn change_cortical_area_region_moves_and_refuses_added_violations() {
    let board = build_board();
    let Board {
        brain,
        outer,
        sibling,
        a,
        c,
        b,
        ..
    } = &board;
    let (status, body) = brain.map(a, c, rule("projector"));
    assert_eq!(status, 200, "a -> c stays inside Outer: {body}");

    let violations = brain.violations_of_the_file(b, sibling);

    // a would leave Outer while c (not moved) cannot become an input of Outer: refused
    let path = "/v1/region/change_cortical_area_region";
    let (status, body) = call(brain.address, "PUT", path, Some(&json!({"cortical_area_id": a, "region_id": sibling})));
    assert_eq!(
        (status, body["message"].as_str().unwrap()),
        (409, crossing("a", "c", "destination is not an input port", "Outer").as_str()),
        "{body}"
    );
    assert!(has(&brain.members()[outer]["areas"], a));

    // An area with no mappings moves freely
    let (status, body) = call(brain.address, "PUT", path, Some(&json!({"cortical_area_id": b, "region_id": outer})));
    assert_eq!(
        (status, body),
        (200, json!({"message": "Cortical area moved", "notices": [], "violations": violations}))
    );
    assert!(has(&brain.members()[outer]["areas"], b));

    // The other names of the fields, and what has to be there
    let (status, body) = call(brain.address, "PUT", path, Some(&json!({"id": b, "new_region_id": sibling})));
    assert_eq!(status, 200, "{body}");
    for (body, message) in [
        (json!({"region_id": sibling}), "cortical_area_id required"),
        (json!({"cortical_id": b, "region_id": " "}), "region_id required"),
        (
            json!({"cortical_id": UNKNOWN_AREA, "region_id": sibling}),
            "One of the cortical areas doesn't exist",
        ),
    ] {
        let (status, reply) = call(brain.address, "PUT", path, Some(&body));
        assert_eq!((status, reply["message"].as_str().unwrap()), (400, message), "{body}");
    }
}

#[cfg(feature = "old-formats")]
#[test]
fn relocate_members_with_parent_region_id_moves_regions_and_areas() {
    let board = build_board();
    let Board {
        brain, inner, sibling, c, b, ..
    } = &board;
    let violations = brain.violations_of_the_file(b, sibling);
    let (status, body) = call(
        brain.address,
        "PUT",
        "/v1/region/relocate_members",
        Some(&json!({
            inner: {"parent_region_id": sibling, "coordinate_2d": [1, 2]},
            c: {"parent_region_id": sibling, "coordinate_2d": [3, 4]}
        })),
    );
    assert_eq!(status, 200, "{body}");
    assert!(body["notices"].is_array() && body["violations"].is_array(), "{body}");
    let members = brain.members();
    assert_eq!(members[inner]["parent_region_id"], json!(sibling));
    assert!(has(&members[sibling]["areas"], c));

    // Moving a region under its own descendant is refused
    let path = "/v1/region/change_region_parent";
    let (status, _) = call(
        brain.address,
        "PUT",
        path,
        Some(&json!({"region_id": sibling, "parent_region_id": inner})),
    );
    assert_eq!(status, 400);
    for (body, message) in [
        (json!({"parent_region_id": inner}), "region_id required"),
        (json!({"region_id": inner}), "parent_region_id required"),
        (
            json!({"region_id": brain.root, "parent_region_id": inner}),
            "The main circuit can't be moved or deleted",
        ),
    ] {
        let (status, reply) = call(brain.address, "PUT", path, Some(&body));
        assert_eq!((status, reply["message"].as_str().unwrap()), (400, message), "{body}");
    }
    let (status, body) = call(brain.address, "PUT", path, Some(&json!({"id": inner, "new_parent_id": brain.root})));
    assert_eq!(
        (status, body),
        (200, json!({"message": "Region parent changed", "notices": [], "violations": violations}))
    );
    assert_eq!(brain.members()[inner]["parent_region_id"], json!(brain.root));
}

#[cfg(feature = "old-formats")]
#[test]
fn a_mapping_across_an_edge_needs_ports_and_a_move_reports_what_it_marks() {
    let board = build_board();
    let Board {
        brain, outer, sibling, a, b, ..
    } = &board;
    let violations = brain.violations_of_the_file(b, sibling);
    // Power is in the root region
    let (status, properties) = call(
        brain.address,
        "POST",
        "/v1/cortical_area/cortical_area_properties",
        Some(&json!({"cortical_id": POWER})),
    );
    assert_eq!(status, 200, "{properties}");
    let power = properties["cortical_name"].as_str().unwrap().to_string();

    let (status, body) = brain.map(POWER, b, rule("projector"));
    assert_eq!(
        (status, &body["code"], body["message"].as_str().unwrap()),
        (
            409,
            &json!(409),
            crossing(&power, "b", "destination is not an input port", "Sibling").as_str()
        )
    );
    let (status, body) = brain.put_region(sibling, json!({"designated_inputs": [b], "region_type": "Undefined"}));
    assert_eq!(status, 200, "{body}");
    let (status, body) = brain.map(POWER, b, rule("projector"));
    assert_eq!(status, 200, "{body}");
    assert_eq!(brain.members()[sibling]["inputs"], json!([b]));

    // Taking the port away again would leave the mapping crossing
    let (status, body) = brain.put_region(
        sibling,
        json!({"region_title": "Renamed", "coordinates_2d": [9, 9], "designated_inputs": []}),
    );
    assert_eq!(
        (status, body["message"].as_str().unwrap()),
        (409, crossing(&power, "b", "destination is not an input port", "Sibling").as_str())
    );
    let members = brain.members();
    assert_eq!(
        (
            &members[sibling]["title"],
            &members[sibling]["coordinate_2d"],
            &members[sibling]["designated_inputs"]
        ),
        (&json!("Sibling"), &json!([0, 0]), &json!([b])),
        "a refused request changes nothing"
    );
    let (status, body) = brain.put_region(sibling, json!({"region_title": "Renamed"}));
    assert_eq!(status, 200, "{body}");
    assert_eq!(brain.members()[sibling]["title"], json!("Renamed"));

    // A moved port leaves the old region and is marked on the new one
    let (status, body) = call(
        brain.address,
        "PUT",
        "/v1/region/relocate_members",
        Some(&json!({b: {"parent_region_id": outer}, a: {"parent_region_id": sibling}})),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["notices"],
        json!([
            "b was an input port of Renamed and was removed from its ports",
            "b was designated as an input port of Outer because its mappings cross that region's edge"
        ]),
        "{body}"
    );
    assert_eq!(body["violations"], violations);
    assert_eq!(brain.members()[outer]["designated_inputs"], json!([b]));
}

#[cfg(feature = "old-formats")]
#[test]
fn a_region_is_made_with_its_ports_or_not_at_all() {
    let board = build_board();
    let Board { brain, sibling, a, c, b, .. } = &board;
    let new = |extra: Value| {
        let mut body = json!({"title": "Made", "coordinates_2d": [0, 0], "coordinates_3d": [0, 0, 0], "areas": [b]});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        call(brain.address, "POST", "/v1/region/region", Some(&body))
    };
    let before = brain.members();
    for (extra, message) in [
        (
            json!({"designated_inputs": b}),
            "designated_inputs/designated_outputs must be JSON arrays of cortical id strings",
        ),
        (
            json!({"designated_outputs": null}),
            "designated_inputs/designated_outputs must be JSON arrays of cortical id strings",
        ),
        (
            json!({"designated_inputs": [1]}),
            "designated_inputs/designated_outputs entries must be strings (base64 cortical ids)",
        ),
        (
            json!({"port_encoding": 1}),
            "port_encoding must be a JSON object keyed by designated area id",
        ),
    ] {
        let (status, reply) = new(extra.clone());
        assert_eq!((status, reply["message"].as_str().unwrap()), (400, message), "{extra}");
    }
    assert_eq!(brain.members(), before);

    // a is no member of the new region, so it is no port of it. An entry may name its source, as staging stores it
    let (status, made) = new(json!({
        "designated_inputs": [b, a], "designated_outputs": [b],
        "port_encoding": {b: {"kind": "Misc", "source": "author"}, a: {"kind": "Boolean"}}
    }));
    assert_eq!(status, 200, "{made}");
    let id = made["region_id"].as_str().unwrap().to_string();
    let id = id.as_str();
    let members = brain.members();
    assert_eq!(
        (&members[id]["designated_inputs"], &members[id]["designated_outputs"]),
        (&json!([b]), &json!([b]))
    );
    assert_eq!(
        members[id]["port_encoding"],
        json!({b: {"kind": "Misc", "signed": null, "frame": null, "positioning": null, "source": "author"}})
    );

    // Moving members in marks those that need it, and the reply says so
    let (status, body) = brain.map(a, c, rule("projector"));
    assert_eq!(status, 200, "{body}");
    let (status, made) = call(
        brain.address,
        "POST",
        "/v1/region/region",
        Some(&json!({"title": "Second", "parent_region_id": board.outer, "coordinates_2d": [0, 0], "coordinates_3d": [0, 0, 0], "areas": [c]})),
    );
    assert_eq!(status, 200, "{made}");
    assert_eq!(
        (&made["notices"], &made["inputs"]),
        (
            &json!(["c was designated as an input port of Second because its mappings cross that region's edge"]),
            &json!([c])
        ),
        "{made}"
    );
    assert!(made.get("outputs").is_none(), "{made}");
    let second = made["region_id"].as_str().unwrap().to_string();

    // Refused by the board rule: nothing is made
    let before = brain.members();
    let (status, reply) = call(
        brain.address,
        "POST",
        "/v1/region/region",
        Some(&json!({"title": "Third", "parent_region_id": sibling, "coordinates_2d": [0, 0], "coordinates_3d": [0, 0, 0], "areas": [a]})),
    );
    assert_eq!(status, 409, "{reply}");
    assert_eq!(brain.members(), before);

    // Deleting a region moves its members up
    let (status, body) = call(brain.address, "DELETE", "/v1/region/region", Some(&json!({"region_id": second})));
    assert_eq!((status, body), (200, json!({"message": "Brain region deleted", "region_id": second})));
    assert!(has(&brain.members()[&board.outer]["areas"], c));
}

#[cfg(feature = "old-formats")]
#[test]
fn memory_inputs_learned_mappings_and_clones_are_refused_by_the_board_rule() {
    let board = build_board();
    let Board {
        brain, outer, sibling, a, b, ..
    } = &board;
    let memory = brain.make_memory("m", sibling, 140);
    let (status, body) = brain.map(a, &memory, rule("episodic_memory"));
    let expected = "Rejected: it would add mappings that cross a brain region edge";
    assert_eq!(status, 409, "{body}");
    assert!(body["message"].as_str().unwrap().starts_with(expected), "{body}");

    let (status, body) = brain.map(&memory, a, learned_rule());
    assert_eq!(status, 409, "{body}");
    assert!(body["message"].as_str().unwrap().starts_with(expected), "{body}");

    // The clone would take the mapping into b with it, and it is no port
    let (status, body) = brain.put_region(sibling, json!({"designated_inputs": [b]}));
    assert_eq!(status, 200, "{body}");
    let (status, body) = brain.put_region(outer, json!({"designated_outputs": [a]}));
    assert_eq!(status, 200, "{body}");
    let (status, body) = brain.map(a, b, rule("projector"));
    assert_eq!(status, 200, "{body}");
    let count = brain.area_count();
    let clone = json!({"source_area_id": b, "new_name": "b2", "coordinates_3d": [5, 5, 5], "coordinates_2d": [1, 1], "parent_region_id": sibling, "clone_cortical_mapping": true});
    let (status, body) = call(brain.address, "POST", "/v1/cortical_area/clone", Some(&clone));
    assert_eq!(
        (status, body["message"].as_str().unwrap()),
        (409, crossing("a", "b2", "destination is not an input port", "Sibling").as_str())
    );
    assert_eq!(brain.area_count(), count, "no copy is left");
}

/// A sensor area in the root region, and a region `Circuit` with one custom area
fn build_encoding_brain() -> (Brain, String, String, String) {
    let brain = Brain::start();
    let circuit = brain.make_region("Circuit", &brain.root);
    let port = brain.make_area("port", &circuit, 100);
    // Unsigned percentage, absolute and linear
    let body = json!({"cortical_id": "ipro", "cortical_type": "IPU", "group_id": 0, "device_count": 1, "coordinates_3d": [0, 200, 0],
        "per_device_dimensions": [1, 1, 10], "data_type_configs_by_subunit": {"0": 1}});
    let (status, made) = call(brain.address, "POST", "/v1/cortical_area/cortical_area", Some(&body));
    assert_eq!(status, 200, "{made}");
    let sensor = made["cortical_id"].as_str().unwrap().to_string();
    (brain, circuit, sensor, port)
}

#[cfg(feature = "old-formats")]
#[test]
fn region_reads_return_port_encoding_set_clear_and_validation() {
    let (brain, circuit, sensor, port) = build_encoding_brain();
    let encoding = || brain.members()[&circuit]["port_encoding"].clone();

    // No designation yet: reads return an empty object, not a missing key
    assert_eq!(encoding(), json!({}));
    let (status, body) = brain.put_region(&circuit, json!({"designated_inputs": [port]}));
    assert_eq!(status, 200, "{body}");

    // Wiring a sensor area to the port: the read shows the derived entry
    let (status, body) = brain.map(&sensor, &port, rule("projector"));
    assert_eq!(status, 200, "{body}");
    let derived = json!({&port: {"kind": "Percentage", "signed": false, "frame": "Absolute", "positioning": "Linear", "source": "wiring"}});
    assert_eq!(encoding(), derived);

    // Set an author entry
    let (status, body) = brain.put_region(&circuit, json!({"port_encoding": {&port: {"kind": "Boolean", "signed": false}}}));
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        encoding(),
        json!({&port: {"kind": "Boolean", "signed": false, "frame": null, "positioning": null, "source": "author"}})
    );

    // The single-region read carries it too
    let (status, body) = call(brain.address, "GET", &format!("/v1/region/region/{circuit}"), None);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["port_encoding"][&port]["source"], "author");

    // Clear: derivation resumes
    let (status, body) = brain.put_region(&circuit, json!({"port_encoding": {&port: null}}));
    assert_eq!(status, 200, "{body}");
    assert_eq!(encoding(), derived);
}

#[cfg(feature = "old-formats")]
#[test]
fn invalid_port_encoding_requests_are_refused_and_change_nothing() {
    let (brain, circuit, sensor, port) = build_encoding_brain();
    let (status, body) = brain.put_region(&circuit, json!({"designated_inputs": [port]}));
    assert_eq!(status, 200, "{body}");

    for bad in [
        json!({&port: {"kind": "Wobbly"}}),
        json!({&port: {"frame": "Sideways"}}),
        json!({&port: {"positioning": "Diagonal"}}),
        json!({&port: {"signed": "yes"}}),
        json!({&port: {"source": "wiring"}}),
        json!({&port: {"colour": "red"}}),
        json!({"not base64!": {"kind": "Boolean"}}),
    ] {
        let (status, body) = brain.put_region(&circuit, json!({"port_encoding": bad}));
        assert_eq!(status, 400, "{bad}: {body}");
    }
    let (_, body) = brain.put_region(&circuit, json!({"port_encoding": {&port: {"signed": "yes"}}}));
    assert_eq!(
        body["message"],
        json!(format!(
            "port_encoding entry for {port}: Bad Parameters: port_encoding signed \"yes\" must be true, false or null"
        ))
    );

    // An area that is not a designated port of the region
    let (status, body) = brain.put_region(&circuit, json!({"port_encoding": {&sensor: {"kind": "Boolean"}}}));
    assert_eq!(status, 409, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .ends_with("it is not a designated input or output of brain region Circuit"),
        "{body}"
    );

    assert_eq!(brain.members()[&circuit]["port_encoding"], json!({}));
}

#[test]
fn undesignating_the_port_drops_its_entry_from_reads() {
    let (brain, circuit, _, port) = build_encoding_brain();
    let encoding = || brain.members()[&circuit]["port_encoding"].clone();
    let (status, body) = brain.put_region(
        &circuit,
        json!({"designated_inputs": [port], "port_encoding": {&port: {"kind": "Misc", "frame": "Incremental"}}}),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(encoding()[&port]["kind"], "Misc");

    let (status, body) = brain.put_region(&circuit, json!({"designated_inputs": []}));
    assert_eq!(status, 200, "{body}");
    assert_eq!(encoding(), json!({}));
}

//region Waiting block

impl Brain {
    /// A region with an input port of a stated signal type, an output port, and a mapping from one to the other
    fn make_source(&self) -> String {
        let region = self.make_region("Source", &self.root);
        let body = json!({"cortical_name": "In", "cortical_dimensions": [3, 1, 2], "coordinates_3d": [0, 10, 0], "brain_region_id": region});
        let (status, made) = call(self.address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&body));
        assert_eq!(status, 200, "{made}");
        let input = made["cortical_id"].as_str().unwrap().to_string();
        let output = self.make_area("Out", &region, 20);
        let (status, reply) = self.map(&input, &output, rule("projector"));
        assert_eq!(status, 200, "{reply}");
        let mut encoding = serde_json::Map::new();
        encoding.insert(input.clone(), json!({"kind": "Boolean", "signed": false}));
        let ports = json!({"designated_inputs": [input], "designated_outputs": [output], "port_encoding": encoding});
        let (status, reply) = self.put_region(&region, ports);
        assert_eq!(status, 200, "{reply}");
        region
    }

    fn clone_region(&self, region: &str, title: &str) -> (u16, Value) {
        call(
            self.address,
            "POST",
            "/v1/region/clone",
            Some(&json!({"source_region_id": region, "region_name": title})),
        )
    }

    /// In the form of the Brain Visualizer: all but the parent is in the query
    fn confirm(&self, amalgamation: &str, parent: &str) -> (u16, Value) {
        let path = format!(
            "/v1/genome/amalgamation_destination?circuit_origin_x=40&circuit_origin_y=0&circuit_origin_z=0&amalgamation_id={amalgamation}&rewire_mode=rewire_all"
        );
        call(self.address, "POST", &path, Some(&json!({"brain_region_id": parent})))
    }

    fn waiting(&self) -> Value {
        let (status, health) = call(self.address, "GET", "/v1/system/health_check", None);
        assert_eq!(status, 200, "{health}");
        health["amalgamation_pending"].clone()
    }

    fn history(&self) -> Vec<String> {
        let (status, history) = call(self.address, "GET", "/v1/genome/amalgamation_history", None);
        assert_eq!(status, 200, "{history}");
        let entries = history.as_array().expect("a bare list");
        entries.iter().map(|entry| entry["status"].as_str().unwrap().to_string()).collect()
    }
}

#[cfg(feature = "old-formats")]
#[test]
fn a_cloned_region_waits_and_is_placed_with_its_ports_and_signal_types() {
    let brain = Brain::start();
    let source = brain.make_source();
    let (status, queued) = brain.clone_region(&source, " Copy ");
    assert_eq!(status, 200, "{queued}");
    assert_eq!(
        (&queued["message"], &queued["circuit_size"]),
        (&json!("Region clone queued"), &json!([13, 1, 6]))
    );
    let id = queued["amalgamation_id"].as_str().unwrap().to_string();
    let summary = json!({"amalgamation_id": id, "genome_title": "Copy", "circuit_size": [13, 1, 6]});
    assert_eq!(brain.waiting(), summary);
    let (status, pending) = call(brain.address, "GET", "/v1/genome/amalgamation", None);
    assert_eq!((status, &pending["pending"]), (200, &summary), "{pending}");

    let areas_before = brain.area_count();
    let (status, placed) = brain.confirm(&id, &brain.root);
    assert_eq!(status, 200, "{placed}");
    assert_eq!(brain.waiting(), Value::Null);
    assert_eq!(brain.history(), ["pending", "confirmed"]);
    let regions = placed["brain_regions"].as_array().unwrap();
    for (field, expected) in [
        ("message", json!("Amalgamation confirmed")),
        ("skipped_existing_areas", json!([])),
        ("imported_new_area_count", json!(2)),
        ("guest_cortical_area_count", json!(2)),
        ("guest_custom_memory_id_remap_count", json!(2)),
        ("imported_cortical_mappings", json!(1)),
        ("skipped_cortical_mappings", json!(0)),
        ("imported_morphology_count", json!(0)),
        ("skipped_morphology_existing_count", json!(1)),
        ("post_merge_brain_region_count", json!(regions.len())),
        ("post_merge_cortical_area_total", json!(areas_before + 2)),
        ("created_sub_region_count", json!(0)),
        ("modulator_notices", json!([])),
        ("imported_modulator_count", json!(0)),
        ("imported_classifier_count", json!(0)),
    ] {
        assert_eq!(placed[field], expected, "{field}");
    }

    let members = brain.members();
    let (old, new) = (&members[&source], &members[&id]);
    assert_eq!((&new["title"], &new["parent_region_id"]), (&json!("Copy"), &json!(brain.root)));
    let listed = regions
        .iter()
        .find(|region| region["region_id"] == id.as_str())
        .expect("the new region is listed");
    let types = |region: &Value| region["port_encoding"].as_object().unwrap().values().cloned().collect::<Vec<_>>();
    assert_eq!(types(new), types(old));
    assert_eq!(listed["port_encoding"], new["port_encoding"]);
    for list in ["designated_inputs", "designated_outputs"] {
        assert_eq!(new[list].as_array().unwrap().len(), 1, "{new}");
        assert_eq!(listed[list], new[list]);
        assert_ne!(old[list], new[list]);
    }
}

#[cfg(feature = "old-formats")]
#[test]
fn a_waiting_block_is_cancelled_and_what_cannot_be_cloned_is_refused() {
    let brain = Brain::start();
    let source = brain.make_source();
    let cancel = || call(brain.address, "DELETE", "/v1/genome/amalgamation_cancellation", None);
    let cancelled = (200, json!({"message": "Amalgamation cancelled"}));
    assert_eq!(cancel(), cancelled);

    let (status, reply) = brain.clone_region(&brain.root, "Copy");
    assert_eq!((status, &reply["message"]), (403, &json!("The whole brain can't be copied as a circuit. Choose a circuit inside it. The brain is unchanged")));
    assert_eq!(brain.clone_region("00000000-0000-0000-0000-000000000000", "Copy").0, 404);
    assert_eq!(brain.history(), Vec::<String>::new());

    assert_eq!(brain.clone_region(&source, "Copy").0, 200);
    let areas = brain.area_count();
    assert_eq!(cancel(), cancelled);
    assert_eq!((brain.waiting(), brain.area_count()), (Value::Null, areas));
    assert_eq!(brain.history(), ["pending", "cancelled"]);
}

#[cfg(feature = "old-formats")]
#[test]
fn one_block_waits_at_a_time_until_its_own_id_or_a_new_brain() {
    let brain = Brain::start();
    let source = brain.make_source();
    let (status, reply) = brain.confirm("none", &brain.root);
    assert_eq!((status, &reply["message"]), (400, &json!("No circuit is waiting to be added. The brain is unchanged")));

    let (status, queued) = brain.clone_region(&source, "Copy");
    assert_eq!(status, 200, "{queued}");
    let id = queued["amalgamation_id"].as_str().unwrap();
    let (status, reply) = brain.clone_region(&source, "Again");
    let pending_text = "Another circuit is already waiting to be added. Add it or cancel it first. The brain is unchanged";
    assert_eq!((status, &reply["message"]), (400, &json!(pending_text)));
    let (status, reply) = brain.confirm("other", &brain.root);
    let mismatch = "Another circuit is waiting now, not the one you chose. The brain is unchanged. Add or cancel that one, then choose yours again";
    assert_eq!((status, &reply["message"]), (400, &json!(mismatch)));
    assert_eq!(brain.waiting()["amalgamation_id"], id);

    let (status, reply) = call(brain.address, "POST", "/v1/genome/upload/barebones", None);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(brain.waiting(), Value::Null);
    assert_eq!(brain.history(), ["pending"]);
}

#[cfg(feature = "old-formats")]
#[test]
fn a_block_that_cannot_be_placed_stops_waiting_and_changes_nothing() {
    let brain = Brain::start();
    let source = brain.make_source();
    let (status, queued) = brain.clone_region(&source, "Copy");
    assert_eq!(status, 200, "{queued}");
    let before = (brain.members(), brain.area_count());
    let (status, reply) = brain.confirm(queued["amalgamation_id"].as_str().unwrap(), "00000000-0000-0000-0000-000000000000");
    assert_eq!(status, 400, "{reply}");
    assert_eq!(reply["message"], "The circuit you want to add this to doesn't exist. Add this circuit again and choose another place. The brain is unchanged");
    assert_eq!((brain.members(), brain.area_count()), before);
    assert_eq!(brain.waiting(), Value::Null);
    assert_eq!(brain.history(), ["pending", "cancelled"]);
}

//endregion
