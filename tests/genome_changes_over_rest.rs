//! The record of genome changes over HTTP against the real designer brain server
#![cfg(feature = "runtime_feagi_design_server")]

use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

use feagi_genome::genome_worker::genome_server::genome_load::GenomeGate;

type FIQ = FeagiIndexQuantizationLegacy;
type StorageGenome = GenomeStorageLiteOrFull<FIQ>;

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

/// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>, agent: Option<&str>) -> (u16, Value) {
    send(address, method, path, body.map(Value::to_string).unwrap_or_default().as_bytes(), agent)
}

fn send(address: SocketAddr, method: &str, path: &str, body: &[u8], agent: Option<&str>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let agent = agent.map(|agent| format!("X-FEAGI-Agent-Id: {agent}\r\n")).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{agent}\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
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

fn start_genome() -> StorageGenome {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    GenomeStorageLiteOrFull::Lite(GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite())
}

/// Its own gate for each server, kept for as long as the tests run
fn new_gate() -> &'static GenomeGate {
    &vec![GenomeGate::new()].leak()[0]
}

/// The server and its address
fn start_server(genome: StorageGenome) -> (DesignerBrainServerWorker, SocketAddr) {
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: genome,
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
        genome_gate: new_gate(),
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    // Until the first brain is in place
    let start = std::time::Instant::now();
    while call(address, "GET", "/v1/system/health_check", None, None).1["brain_regions_root"].is_null() {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "no brain");
    }
    (brain, address)
}

#[test]
fn a_morphology_edit_is_listed_with_its_shape() {
    let (_server, address) = start_server(start_genome());
    let made = json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 0, 0]]}});
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&made), Some("tool-1"));
    assert_eq!(status, 200, "{reply}");
    let (status, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(status, 200, "{page}");
    println!("{page}");
    assert_eq!(page["latest_sequence"], 1, "{page}");
    assert_eq!(page["changes"][0]["operation"]["kind"], "create_morphology", "{page}");
    assert_eq!(page["changes"][0]["agent_id"], "tool-1", "{page}");
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&made), Some(&"a".repeat(129)));
    assert_eq!(status, 400, "{reply}");
}

/// A server with one recorded change, and its start genome as a file
fn server_with_one_change() -> (DesignerBrainServerWorker, SocketAddr, Vec<u8>) {
    let genome = start_genome().to_file_bytes().unwrap();
    let (server, address) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    let shape = json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 0, 0]]}});
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&shape), None);
    assert_eq!(status, 200, "{reply}");
    (server, address, genome)
}

fn read_since(address: SocketAddr, since: u64) -> Value {
    call(address, "GET", &format!("/v1/genome/changes?since={since}"), None, None).1
}

#[test]
fn a_load_that_is_refused_leaves_the_record() {
    let (_server, address, _) = server_with_one_change();
    let before = read_since(address, 0);
    let (status, reply) = send(address, "POST", "/v1/genome/upload", b"not a genome", None);
    assert_eq!(status, 400, "{reply}");
    assert_eq!(read_since(address, 0), before);
    assert_eq!((before["latest_sequence"].as_u64(), &before["gap"]), (Some(1), &json!(false)), "{before}");
}

/// The essentials with one area of 200 million neurons, which the engine can't hold
fn essentials_with_200_million_neurons() -> StorageGenome {
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap());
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
    generator.neuron_layout =
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            2000, 1000, 100, 1,
        ]));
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
fn a_load_that_fails_after_the_old_brain_stopped_leaves_no_record() {
    let (_server, address, genome) = server_with_one_change();
    let too_large = essentials_with_200_million_neurons().to_file_bytes().unwrap();
    let (status, reply) = send(address, "POST", "/v1/genome/upload", &too_large, None);
    assert_eq!(status, 400, "{reply}");
    // No brain is left, so there is no record to read
    let (status, reply) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!((status, reply["error"].as_str()), (409, Some("NoGenome")), "{reply}");
    assert!(call(address, "GET", "/v1/system/health_check", None, None).1["genome_change_sequence"].is_null());

    let (status, reply) = send(address, "POST", "/v1/genome/upload", &genome, None);
    assert_eq!(status, 200, "{reply}");
    // Only that a genome was loaded is left, and a reader of the old record is told it missed some
    let page = read_since(address, 1);
    println!("{page}");
    let changes = page["changes"].as_array().expect("a page");
    let found = (changes.len(), &changes[0]["operation"]["kind"], &changes[0]["sequence"], &page["gap"]);
    assert_eq!(found, (1, &json!("genome_loaded"), &json!(3), &json!(true)), "{page}");
}

#[test]
fn a_load_leaves_only_that_a_genome_was_loaded() {
    let (_server, address, genome) = server_with_one_change();
    let (status, reply) = send(address, "POST", "/v1/genome/upload?file_name=next", &genome, None);
    assert_eq!(status, 200, "{reply}");
    // A reader that had all of the old brain sees the load
    let page = read_since(address, 1);
    let changes = page["changes"].as_array().expect("a page");
    assert_eq!((changes.len(), &page["gap"]), (1, &json!(false)), "{page}");
    let marker = (
        &changes[0]["operation"],
        &changes[0]["targets"],
        &changes[0]["sequence"],
        &changes[0]["replayable"],
    );
    let operation = json!({"kind": "genome_loaded", "genome_id": "", "genome_title": "next"});
    assert_eq!(
        marker,
        (&operation, &json!([{"kind": "genome", "id": ""}]), &json!(2), &json!(false)),
        "{page}"
    );
    // One that had less is told it missed some, and the old entry is gone
    let page = read_since(address, 0);
    assert_eq!(
        (page["changes"].as_array().map(Vec::len), &page["gap"]),
        (Some(1), &json!(true)),
        "{page}"
    );
}

#[test]
fn every_edit_adds_one_entry_with_the_shapes_studio_reads() {
    let genome = start_genome().to_file_bytes().unwrap();
    let (_server, address) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    let health = || call(address, "GET", "/v1/system/health_check", None, None).1;
    let root = health()["brain_regions_root"].clone();
    let mut last = 0;
    // Makes one request, and gives its reply and the entries it added
    let mut edit = |method: &str, path: &str, body: Value| -> (u16, Value, Vec<Value>) {
        let (status, reply) = call(address, method, path, Some(&body), None);
        let (_, page) = call(address, "GET", &format!("/v1/genome/changes?since={last}"), None, None);
        let changes = page["changes"].as_array().expect("a page").clone();
        for change in &changes {
            last += 1;
            assert_eq!(change["sequence"], last, "{change}");
            assert!(change.get("agent_id").is_none(), "{change}");
        }
        (status, reply, changes)
    };
    let mut one = |method: &str, path: &str, body: Value, kind: &str| -> (Value, Value) {
        let (status, reply, mut changes) = edit(method, path, body);
        assert_eq!((status, changes.len()), (200, 1), "{method} {path} {reply} {changes:?}");
        assert_eq!(changes[0]["operation"]["kind"], kind, "{changes:?}");
        (reply, changes.remove(0))
    };
    let custom = "/v1/cortical_area/custom_cortical_area";
    let area = "/v1/cortical_area/cortical_area";
    let mapping = "/v1/cortical_mapping/mapping_properties";
    let region = "/v1/region/region";

    let holder = json!({"title": "P", "parent_region_id": root, "coordinate_2d": [50, 0], "coordinate_3d": [50, 0, 0]});
    let holder = one("POST", region, holder, "create_brain_region").0["region_id"].clone();
    let new_area =
        |name: &str, x: i32| json!({"cortical_name": name, "cortical_dimensions": [2, 2, 1], "coordinates_3d": [x, 0, 0], "brain_region_id": holder});
    let (made, change) = one("POST", custom, new_area("A", 0), "create_cortical_areas");
    let a = made["cortical_id"].clone();
    let params = &change["operation"]["params"][0];
    assert_eq!((&params["cortical_id"], &params["area_type"]), (&a, &json!("Custom")), "{change}");
    let b = one("POST", custom, new_area("B", 20), "create_cortical_areas").0["cortical_id"].clone();

    let update = json!({"cortical_id": a, "cortical_name": "A2", "neuron_fire_threshold": 2.0});
    let (_, change) = one("PUT", area, update, "update_cortical_area");
    assert_eq!(change["operation"]["cortical_id"], a, "{change}");
    let changes = change["operation"]["changes"].as_object().unwrap();
    assert_eq!(changes.len(), 2, "{change}");
    assert!(changes.keys().all(|key| !change["before"][key].is_null()), "{change}");

    let rule =
        json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false});
    one(
        "PUT",
        mapping,
        json!({"src_cortical_area": b, "dst_cortical_area": a, "mapping_string": [rule.clone()]}),
        "update_cortical_mapping",
    );
    let (_, copy) = one(
        "POST",
        "/v1/cortical_area/clone",
        json!({"source_area_id": b, "new_name": "C", "coordinates_3d": [40, 0, 0], "coordinates_2d": [0, 0], "clone_cortical_mapping": false}),
        "create_cortical_areas",
    );
    assert_eq!(copy["operation"]["params"][0]["origin"], "clone", "{copy}");
    let unit = json!({
        "cortical_id": "imis", "cortical_type": "IPU", "group_id": 0, "device_count": 1, "coordinates_3d": [0, 20, 0],
        "per_device_dimensions": [4, 1, 10], "data_type_configs_by_subunit": {"0": 10},
    });
    let (_, sensor) = one("POST", area, unit, "create_cortical_areas");
    assert_eq!(sensor["operation"]["params"][0]["area_type"], "IPU", "{sensor}");

    let c = copy["operation"]["params"][0]["cortical_id"].clone();
    let new_region = json!({"title": "R", "parent_region_id": root, "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0], "areas": [c]});
    let r = one("POST", region, new_region.clone(), "create_brain_region").0["region_id"].clone();
    one("PUT", region, json!({"region_id": r, "title": "R2"}), "update_brain_region");
    let moved = json!({"cortical_area_id": c, "region_id": holder});
    one("PUT", "/v1/region/change_cortical_area_region", moved, "change_region_membership");
    one("DELETE", region, json!({"region_id": r}), "delete_brain_region_raise_members");
    let r = one("POST", region, new_region, "create_brain_region").0["region_id"].clone();
    one("DELETE", "/v1/region/region_and_members", json!({"region_id": r}), "delete_brain_region");

    let gate = json!({"type": "synaptic.gate", "magnitude_percent": 100.0, "effect_duration_bursts": 3, "rest_bursts": 0, "graded": false});
    one("POST", "/v1/modulator/modulator?modulator_id=Door", gate.clone(), "create_modulator");
    one("PUT", "/v1/modulator/modulator?modulator_id=Door", gate, "update_modulator");
    one(
        "PUT",
        "/v1/modulator/rename",
        json!({"old_modulator_id": "Door", "new_modulator_id": "Gate"}),
        "rename_modulator",
    );
    one("DELETE", "/v1/modulator/modulator", json!({"modulator_id": "Gate"}), "delete_modulator");
    one(
        "POST",
        "/v1/burst_engine/simulation_timestep",
        json!({"simulation_timestep": 0.002}),
        "set_simulation_timestep",
    );

    let memory = json!({"cortical_name": "M", "cortical_dimensions": [1, 1, 1], "coordinates_3d": [60, 0, 0], "brain_region_id": holder, "sub_group_id": "MEMORY"});
    let m = one("POST", custom, memory, "create_cortical_areas").0["cortical_id"].clone();
    let mut remember = rule.clone();
    remember["morphology_id"] = json!("episodic_memory");
    let (_, change) = one(
        "PUT",
        mapping,
        json!({"src_cortical_area": a, "dst_cortical_area": m, "mapping_string": [remember]}),
        "update_cortical_mapping",
    );
    assert!(change["operation"]["twin_cortical_id"].is_string(), "{change}");
    let shape = |offset: i32| json!({"morphology_name": "w", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[offset, 0, 0]]}});
    one("POST", "/v1/morphology/morphology", shape(1), "create_morphology");
    one("PUT", "/v1/morphology/morphology", shape(2), "update_morphology");
    one(
        "PUT",
        "/v1/morphology/rename",
        json!({"old_morphology_id": "w", "new_morphology_id": "x"}),
        "rename_morphology",
    );
    one(
        "DELETE",
        "/v1/morphology/morphology",
        json!({"morphology_name": "x"}),
        "delete_morphology",
    );
    let random = json!({"morphology_name": "y", "morphology_type": "randomizer", "morphology_parameters": {}});
    one("POST", "/v1/morphology/morphology", random, "create_morphology");
    let ports = json!({"title": "Q", "parent_region_id": root, "coordinate_2d": [9, 9], "coordinate_3d": [9, 9, 9]});
    let q = one("POST", region, ports, "create_brain_region").0["region_id"].clone();
    let inside = json!({"cortical_name": "D", "cortical_dimensions": [1, 1, 1], "coordinates_3d": [80, 0, 0], "brain_region_id": q});
    let d = one("POST", custom, inside, "create_cortical_areas").0["cortical_id"].clone();
    let port = json!({d.as_str().unwrap(): {"kind": "Percentage"}});
    one(
        "PUT",
        region,
        json!({"region_id": q, "designated_inputs": [d], "port_encoding": port}),
        "update_brain_region",
    );
    one(
        "PUT",
        region,
        json!({"region_id": q, "port_encoding": {d.as_str().unwrap(): null}}),
        "update_brain_region",
    );
    one(
        "POST",
        "/v1/modulator/modulator?modulator_id=Kept",
        json!({"type": "synaptic.gate", "magnitude_percent": 50.0, "effect_duration_bursts": 2, "rest_bursts": 1, "graded": false}),
        "create_modulator",
    );

    let (_, change) = one("DELETE", area, json!({"cortical_id": a}), "delete_cortical_area");
    assert!(change["before"]["area"]["area_type"].is_string(), "{change}");
    // A refused edit and one of nothing add no entry
    for body in [json!({"cortical_id": a}), json!({"cortical_id": "bm9uZXh4eHg="})] {
        let (status, _, changes) = edit("DELETE", area, body);
        assert!(status != 200 && changes.is_empty(), "{status} {changes:?}");
    }
    let nothing = json!({"src_cortical_area": b, "dst_cortical_area": b});
    assert_eq!(edit("DELETE", "/v1/cortical_mapping/mapping", nothing).2.len(), 0);
    let (_, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(health()["genome_change_sequence"], page["latest_sequence"], "{page}");

    // Replayed in order on a copy of the start genome, the changes make the same brain, and only once
    let (_, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    let recorded = page["changes"].as_array().expect("a page");
    let (_other_server, other) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    let apply = |change: &Value| call(other, "POST", "/v1/genome/changes/apply", Some(change), None);
    for change in recorded {
        let (status, reply) = apply(change);
        assert_eq!((status, &reply["status"]), (200, &json!("applied")), "{reply} {change}");
    }
    let seen = |address: SocketAddr| {
        let health = call(address, "GET", "/v1/system/health_check", None, None).1;
        let hashes = ["brain_regions", "cortical_areas", "brain_geometry", "morphologies", "cortical_mappings"];
        let hashes: Vec<Value> = hashes.iter().map(|part| health[format!("{part}_hash")].clone()).collect();
        let modulators = call(address, "GET", "/v1/modulator/modulators", None, None);
        let timestep = call(address, "GET", "/v1/burst_engine/simulation_timestep", None, None);
        assert_eq!((modulators.0, timestep.0), (200, 200), "{modulators:?} {timestep:?}");
        (hashes, modulators, timestep)
    };
    let start = std::time::Instant::now();
    while seen(address) != seen(other) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?} {:?}",
            seen(address),
            seen(other)
        );
    }
    for change in recorded {
        assert_eq!(apply(change).1, json!({"status": "already_applied", "sequence": null}), "{change}");
    }
    let (_, copied) = call(other, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(copied["latest_sequence"], page["latest_sequence"], "{copied}");
    assert_eq!(copied["changes"][0]["origin"], "replayed", "{copied}");
    assert_eq!(copied["changes"][0]["change_id"], recorded[0]["change_id"], "{copied}");
    // A change that doesn't fit is refused and records nothing
    let mut misfit = recorded[0].clone();
    misfit["change_id"] = json!("another");
    let (status, reply) = apply(&misfit);
    assert_eq!(status, 409, "{reply}");
    assert!(reply["error_data"]["Conflict"].is_string(), "{reply}");
    let (_, after) = call(other, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(after["latest_sequence"], copied["latest_sequence"], "{after}");
}

/// Replays all of `from` on `to`, and waits until both brains read the same
fn replay_matches(from: SocketAddr, to: SocketAddr) {
    let (_, page) = call(from, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(page["has_more"], false, "{page}");
    for change in page["changes"].as_array().expect("a page") {
        let (status, reply) = call(to, "POST", "/v1/genome/changes/apply", Some(change), None);
        assert_eq!((status, &reply["status"]), (200, &json!("applied")), "{reply} {change}");
    }
    let seen = |address: SocketAddr| {
        let health = call(address, "GET", "/v1/system/health_check", None, None).1;
        let hashes = ["brain_regions", "cortical_areas", "brain_geometry", "morphologies", "cortical_mappings"];
        let hashes: Vec<Value> = hashes.iter().map(|part| health[format!("{part}_hash")].clone()).collect();
        let areas = call(address, "GET", "/v1/cortical_area/cortical_area_id_list", None, None).1;
        let mut ids: Vec<String> = areas["cortical_ids"].as_array().expect("ids").iter().map(Value::to_string).collect();
        ids.sort();
        let properties: Vec<Value> = ids
            .iter()
            .map(|id| {
                let body = json!({"cortical_id": serde_json::from_str::<Value>(id).unwrap()});
                let (status, reply) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&body), None);
                assert_eq!(status, 200, "{reply}");
                reply
            })
            .collect();
        (hashes, ids, properties)
    };
    let start = std::time::Instant::now();
    while seen(from) != seen(to) {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}\n{:?}", seen(from), seen(to));
    }
}

#[test]
fn several_deletes_group_moves_and_unit_resizes_replay() {
    let genome = start_genome().to_file_bytes().unwrap();
    let (_server, address) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    let root = call(address, "GET", "/v1/system/health_check", None, None).1["brain_regions_root"].clone();
    let ok = |method: &str, path: &str, body: Value| -> Value {
        let (status, reply) = call(address, method, path, Some(&body), None);
        assert_eq!(status, 200, "{method} {path} {body} {reply}");
        reply
    };
    let area = "/v1/cortical_area/cortical_area";

    let holder = json!({"title": "P", "parent_region_id": root, "coordinate_2d": [50, 0], "coordinate_3d": [50, 0, 0]});
    let holder = ok("POST", "/v1/region/region", holder)["region_id"].clone();
    let new_area = |name: &str, x: i32, kind: Option<&str>| {
        let mut body = json!({"cortical_name": name, "cortical_dimensions": [1, 1, 1], "coordinates_3d": [x, 0, 0], "brain_region_id": holder});
        if let Some(kind) = kind {
            body["sub_group_id"] = json!(kind);
        }
        ok("POST", "/v1/cortical_area/custom_cortical_area", body)["cortical_id"].clone()
    };
    let (a, b, m) = (new_area("A", 0, None), new_area("B", 20, None), new_area("M", 40, Some("MEMORY")));
    let rule =
        |name: &str| json!({"morphology_id": name, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false});
    let mapping = "/v1/cortical_mapping/mapping_properties";
    ok(
        "PUT",
        mapping,
        json!({"src_cortical_area": a, "dst_cortical_area": m, "mapping_string": [rule("episodic_memory")]}),
    );
    ok(
        "PUT",
        mapping,
        json!({"src_cortical_area": b, "dst_cortical_area": a, "mapping_string": [rule("All to All")]}),
    );

    // Two groups of a unit of one area, then they swap, and both are made larger
    let unit = |key: &str, group: u16, devices: u32, extra: Value| {
        let mut body = json!({
            "cortical_id": key, "cortical_type": "IPU", "group_id": group, "device_count": devices,
            "coordinates_3d": [0, 20 + 40 * i32::from(group), 0], "data_type_configs_by_subunit": {},
        });
        for (name, value) in extra.as_object().unwrap() {
            body[name] = value.clone();
        }
        ok("POST", area, body)
    };
    let sized = |x: u32| json!({"per_device_dimensions": [x, 1, 10], "data_type_configs_by_subunit": {"0": 10}});
    let first = unit("imis", 0, 1, sized(4))["cortical_id"].clone();
    let second = unit("imis", 1, 1, sized(2))["cortical_id"].clone();
    let moves = json!({"moves": [{"cortical_id": first, "group_id": 1}, {"cortical_id": second, "group_id": 0}]});
    let moved = ok("POST", "/v1/cortical_area/move_groups", moves);
    assert_eq!(moved["moved"].as_array().map(Vec::len), Some(2), "{moved}");
    unit("imis", 1, 3, sized(4));
    unit("imis", 0, 1, sized(5));
    // A unit of several areas
    let every_area = json!({"data_type_configs_by_subunit": (0..9).map(|area| (area.to_string(), 9)).collect::<std::collections::BTreeMap<_, _>>()});
    unit("isvi", 0, 1, every_area.clone());
    unit("isvi", 0, 2, every_area);

    let several = json!({"cortical_ids": [b, a, m]});
    ok("DELETE", "/v1/cortical_area/multi/cortical_area", several);

    let (_, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    println!(
        "{}",
        page["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| format!("{}\n", change["operation"]))
            .collect::<String>()
    );
    let (_other_server, other) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    replay_matches(address, other);
}

#[test]
fn a_change_from_before_a_load_that_no_longer_fits_is_refused() {
    let genome = start_genome().to_file_bytes().unwrap();
    let (_server, address) = start_server(StorageGenome::from_file_bytes(&genome).unwrap());
    let shape = |offset: i32| json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[offset, 0, 0]]}});
    for (method, offset) in [("POST", 0), ("PUT", 1)] {
        let (status, reply) = call(address, method, "/v1/morphology/morphology", Some(&shape(offset)), None);
        assert_eq!(status, 200, "{reply}");
    }
    let update = call(address, "GET", "/v1/genome/changes?since=1", None, None).1["changes"][0].clone();
    let (status, reply) = send(address, "POST", "/v1/genome/upload", &genome, None);
    assert_eq!(status, 200, "{reply}");
    let (status, reply) = call(address, "POST", "/v1/genome/changes/apply", Some(&update), None);
    assert_eq!(status, 409, "{reply}");
    assert!(reply["error_data"]["Conflict"].is_string(), "{reply}");
    let page = call(address, "GET", "/v1/genome/changes?since=0", None, None).1;
    assert_eq!(page["latest_sequence"], 3, "{page}");
}
