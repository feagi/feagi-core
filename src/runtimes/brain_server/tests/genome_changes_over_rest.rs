//! The record of genome changes over HTTP against the real designer brain server

use super::ports;

use crate::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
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
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};


type FIQ = FeagiIndexQuantizationLegacy;
type StorageGenome = GenomeStorageLiteOrFull<FIQ>;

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

/// The server and its address
fn start_server(genome: StorageGenome) -> (DesignerBrainServerWorker, SocketAddr) {
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        advertised_addresses: Default::default(),
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: genome,
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
        auto_create_missing_cortical_areas: true,
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    // Until the first brain is in place
    let start = std::time::Instant::now();
    while call(address, "GET", "/v1/system/health_check", None, None).1["brain_regions_root"].is_null() {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "no brain");
    }
    (brain, address)
}

#[cfg(feature = "old-formats")]
#[test]
fn a_morphology_edit_is_listed_with_its_shape() {
    let (_server, address) = start_server(start_genome());
    let made = json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 0, 0]]}, "agent_id": "old"});
    // A program that still says who it is, is not refused, and nothing of it is kept
    let (status, reply) = call(address, "POST", "/v1/morphology/morphology", Some(&made), Some("old"));
    assert_eq!(status, 200, "{reply}");
    let (status, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["latest_sequence"], 1, "{page}");
    let change = &page["changes"][0];
    assert_eq!(change["operation"]["kind"], "create_morphology", "{page}");
    assert_eq!((&change["origin"], &change["source"], &change["replayable"]), (&json!("local"), &json!("request"), &json!(true)), "{page}");
    assert_eq!(change["targets"], json!([{"kind": "morphology", "id": "v"}]), "{page}");
    assert_eq!(change["change_id"], change["group_id"], "{page}");
    assert!(change["timestamp_ms"].as_u64().is_some_and(|time| time > 1_700_000_000_000), "{page}");
    assert!(change["after"]["name"] == "v" && change.get("agent_id").is_none(), "{page}");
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

    let (status, reply) = send(address, "POST", "/v1/genome/upload", &genome, None);
    assert_eq!(status, 200, "{reply}");
    // Nothing is left of the old record, and a reader of it is told it missed some
    let page = read_since(address, 1);
    assert_eq!((page["changes"].as_array().map(Vec::len), &page["gap"]), (Some(0), &json!(true)), "{page}");
}

#[test]
fn a_load_leaves_a_gap_and_no_entry() {
    let (_server, address, genome) = server_with_one_change();
    let (status, reply) = send(address, "POST", "/v1/genome/upload", &genome, None);
    assert_eq!(status, 200, "{reply}");
    // A reader that had all of the old brain is told all the same
    for since in [0, 1] {
        let page = read_since(address, since);
        assert_eq!((page["changes"].as_array().map(Vec::len), &page["gap"]), (Some(0), &json!(true)), "{page}");
    }
    assert_eq!(read_since(address, 2)["gap"], json!(false));
}

#[test]
fn a_reset_clears_the_record() {
    let (_server, address, genome) = server_with_one_change();
    let (status, reply) = call(address, "POST", "/v1/genome/reset", None, None);
    assert_eq!(status, 200, "{reply}");
    let (status, reply) = send(address, "POST", "/v1/genome/upload", &genome, None);
    assert_eq!(status, 200, "{reply}");
    let page = read_since(address, 1);
    assert_eq!((page["changes"].as_array().map(Vec::len), &page["gap"]), (Some(0), &json!(true)), "{page}");
}

#[cfg(feature = "old-formats")]
#[test]
fn every_kind_of_edit_is_listed_whole_and_a_limit_out_of_range_is_refused() {
    let (_server, address) = start_server(start_genome());
    let path = "/v1/morphology/morphology";
    let patterns = json!([[["*", 1, "?"], [0, 0, 0]]]);
    let edits = [
        ("POST", path, json!({"morphology_name": "v", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 1, 2]]}})),
        ("PUT", path, json!({"morphology_name": "v", "morphology_type": "patterns", "morphology_parameters": {"patterns": patterns}})),
        ("PUT", "/v1/morphology/rename", json!({"old_morphology_id": "v", "new_morphology_id": "w"})),
        ("DELETE", path, json!({"morphology_name": "w"})),
    ];
    for (method, path, body) in &edits {
        let (status, reply) = call(address, method, path, Some(body), None);
        assert_eq!(status, 200, "{method} {path} {reply}");
    }
    let page = read_since(address, 0);
    let operations: Vec<Value> = page["changes"].as_array().expect("a page").iter().map(|change| change["operation"].clone()).collect();
    assert_eq!(
        operations,
        [
            json!({"kind": "create_morphology", "morphology_id": "v", "morphology": {"type": "vectors", "parameters": [[0, 1, 2]]}}),
            json!({"kind": "update_morphology", "morphology_id": "v", "morphology": {"type": "patterns", "parameters": patterns}}),
            json!({"kind": "rename_morphology", "old_id": "v", "new_id": "w"}),
            json!({"kind": "delete_morphology", "morphology_id": "w"}),
        ],
        "{page}"
    );
    // A cursor from before a restart is ahead of the newest number
    assert_eq!((read_since(address, 4)["gap"].clone(), read_since(address, 5)["gap"].clone()), (json!(false), json!(true)));
    for limit in [0, 10_001] {
        let (status, reply) = call(address, "GET", &format!("/v1/genome/changes?since=0&limit={limit}"), None, None);
        let text = reply.to_string();
        assert!(status != 200 && text.contains("Ask for between 1 and 10000 entries of the change history at a time"), "{status} {text}");
    }
    let (status, reply) = call(address, "GET", "/v1/genome/changes?since=0&limit=10000", None, None);
    assert_eq!(status, 200, "{reply}");
}

#[cfg(feature = "old-formats")]
#[test]
fn every_edit_adds_one_entry_with_the_shapes_studio_reads() {
    let (_server, address) = start_server(start_genome());
    let health = || call(address, "GET", "/v1/system/health_check", None, None).1;
    let start = std::time::Instant::now();
    while health()["brain_regions_root"].is_null() {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "{}", health());
    }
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
        json!({"src_cortical_area": b, "dst_cortical_area": a, "mapping_string": [rule]}),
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
    let unit = json!({
        "cortical_id": "omot", "cortical_type": "OPU", "group_id": 0, "device_count": 1, "coordinates_3d": [0, 40, 0],
        "data_type_configs_by_subunit": {"0": 5},
    });
    let (_, motor) = one("POST", area, unit, "create_cortical_areas");
    assert_eq!(motor["operation"]["params"][0]["area_type"], "OPU", "{motor}");
    let mut memory = new_area("M", 60);
    memory["sub_group_id"] = json!("MEMORY");
    let (_, change) = one("POST", custom, memory, "create_cortical_areas");
    assert_eq!(change["operation"]["params"][0]["area_type"], "Memory", "{change}");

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

    let (_, change) = one("DELETE", area, json!({"cortical_id": a}), "delete_cortical_area");
    assert!(change["before"]["area"]["area_type"].is_string(), "{change}");
    // A refused edit and one of nothing add no entry
    for body in [json!({"cortical_id": a}), json!({"cortical_id": "bm9uZXh4eHg="})] {
        let (status, _, changes) = edit("DELETE", area, body);
        assert!(status != 200 && changes.is_empty(), "{status} {changes:?}");
    }
    // Saying only that memories may be forgotten asks for nothing
    let (status, reply, changes) = edit("PUT", area, json!({"cortical_id": b, "forget_memories": true}));
    assert!(status == 200 && changes.is_empty(), "{status} {reply} {changes:?}");
    let nothing = json!({"src_cortical_area": b, "dst_cortical_area": b});
    assert_eq!(edit("DELETE", "/v1/cortical_mapping/mapping", nothing).2.len(), 0);
}

/// Makes one request, and gives its reply and the entries it added after `last`
fn edited(address: SocketAddr, last: &mut u64, method: &str, path: &str, body: Value) -> (Value, Vec<Value>) {
    let (status, reply) = call(address, method, path, Some(&body), None);
    assert_eq!(status, 200, "{method} {path} {body} {reply}");
    let page = read_since(address, *last);
    *last = page["latest_sequence"].as_u64().expect("a number");
    (reply, page["changes"].as_array().expect("a page").clone())
}

/// The kinds of the entries, which all have to carry the same group and their own ID
fn one_group(changes: &[Value]) -> Vec<&str> {
    assert!(changes.windows(2).all(|pair| pair[0]["group_id"] == pair[1]["group_id"] && pair[0]["change_id"] != pair[1]["change_id"]), "{changes:?}");
    changes.iter().map(|change| change["operation"]["kind"].as_str().expect("a kind")).collect()
}

#[cfg(feature = "old-formats")]
#[test]
fn the_edits_of_one_request_share_a_group() {
    let (_server, address) = start_server(start_genome());
    let root = loop {
        let health = call(address, "GET", "/v1/system/health_check", None, None).1;
        if !health["brain_regions_root"].is_null() {
            break health["brain_regions_root"].clone();
        }
    };
    let region = json!({"title": "P", "parent_region_id": root, "coordinate_2d": [50, 0], "coordinate_3d": [50, 0, 0]});
    let (status, region) = call(address, "POST", "/v1/region/region", Some(&region), None);
    assert_eq!(status, 200, "{region}");
    let mut last = 0;
    let (area, mapping, several) =
        ("/v1/cortical_area/cortical_area", "/v1/cortical_mapping/mapping_properties", "/v1/cortical_area/multi/cortical_area");
    let new_area = |name: &str, x: i32| {
        json!({"cortical_name": name, "cortical_dimensions": [2, 2, 1], "coordinates_3d": [x, 0, 0], "brain_region_id": region["region_id"]})
    };
    let custom = "/v1/cortical_area/custom_cortical_area";
    let a = edited(address, &mut last, "POST", custom, new_area("A", 0)).0["cortical_id"].clone();
    let b = edited(address, &mut last, "POST", custom, new_area("B", 20)).0["cortical_id"].clone();
    let rule =
        json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false});
    edited(address, &mut last, "PUT", mapping, json!({"src_cortical_area": b, "dst_cortical_area": a, "mapping_string": [rule]}));

    let clone = json!({"source_area_id": a, "new_name": "C", "coordinates_3d": [40, 0, 0], "coordinates_2d": [0, 0], "clone_cortical_mapping": true});
    let (_, changes) = edited(address, &mut last, "POST", "/v1/cortical_area/clone", clone);
    assert_eq!(one_group(&changes), ["create_cortical_areas", "update_cortical_mapping"], "{changes:?}");

    let (_, changes) = edited(address, &mut last, "DELETE", "/v1/cortical_mapping/mapping", json!({"src_cortical_area": b, "dst_cortical_area": a}));
    assert_eq!(one_group(&changes), ["update_cortical_mapping"], "{changes:?}");
    let deleted = &changes[0];
    assert!(deleted["operation"]["mapping_data"] == json!([]) && deleted["before"].is_array() && deleted.get("after").is_none(), "{deleted}");

    let (_, changes) = edited(address, &mut last, "PUT", several, json!({"cortical_id_list": [a, b], "neuron_fire_threshold": 3.0}));
    assert_eq!(one_group(&changes), ["update_cortical_area", "update_cortical_area"], "{changes:?}");
    let (_, changes) = edited(address, &mut last, "DELETE", several, json!({"cortical_ids": [a, b]}));
    assert_eq!(one_group(&changes), ["delete_cortical_area", "delete_cortical_area"], "{changes:?}");

    let unit = |devices: u32| {
        json!({"cortical_id": "imis", "cortical_type": "IPU", "group_id": 0, "device_count": devices, "coordinates_3d": [0, 20, 0],
            "per_device_dimensions": [4, 1, 10], "data_type_configs_by_subunit": {"0": 10}})
    };
    let (_, made) = edited(address, &mut last, "POST", area, unit(1));
    let sensor = made[0]["operation"]["params"][0]["cortical_id"].clone();
    let (_, changes) = edited(address, &mut last, "POST", area, unit(2));
    let kinds = one_group(&changes);
    assert!(kinds.contains(&"update_cortical_area"), "{changes:?}");
    let moved = json!({"moves": [{"cortical_id": sensor, "group_id": 7}]});
    let (_, changes) = edited(address, &mut last, "POST", "/v1/cortical_area/move_groups", moved);
    assert_eq!(one_group(&changes), ["move_io_groups"], "{changes:?}");
}

#[test]
fn moving_regions_and_setting_the_frequency_are_recorded() {
    let (_server, address) = start_server(start_genome());
    let root = loop {
        let health = call(address, "GET", "/v1/system/health_check", None, None).1;
        if !health["brain_regions_root"].is_null() {
            break health["brain_regions_root"].clone();
        }
    };
    let mut last = 0;
    let region = |title: &str, x: i32| json!({"title": title, "parent_region_id": root, "coordinate_2d": [x, 0], "coordinate_3d": [x, 0, 0]});
    let outer = edited(address, &mut last, "POST", "/v1/region/region", region("Outer", 50)).0["region_id"].clone();
    let inner = edited(address, &mut last, "POST", "/v1/region/region", region("Inner", 80)).0["region_id"].clone();
    let other = edited(address, &mut last, "POST", "/v1/region/region", region("Other", 120)).0["region_id"].clone();

    let id = inner.as_str().expect("an ID");
    let moved = json!({id: {"parent_region_id": outer, "coordinate_3d": [1, 2, 3]}});
    let (_, changes) = edited(address, &mut last, "PUT", "/v1/region/relocate_members", moved);
    assert_eq!(one_group(&changes), ["change_region_membership", "update_brain_region"], "{changes:?}");

    let change = json!({"region_id": other, "parent_region_id": outer});
    let (_, changes) = edited(address, &mut last, "PUT", "/v1/region/change_region_parent", change);
    assert_eq!(one_group(&changes), ["change_region_membership"], "{changes:?}");

    let (_, changes) = edited(address, &mut last, "PUT", "/v1/burst_engine/config", json!({"burst_frequency_hz": 200.0}));
    assert_eq!(one_group(&changes), ["set_simulation_timestep"], "{changes:?}");
    assert_eq!(changes[0]["operation"]["timestep_s"], 0.005, "{changes:?}");
}

/// What two brains with the same edits read as. The order of lists is not the same from run to run, so it is fixed here
fn brain_as_read(address: SocketAddr) -> (Vec<Value>, Vec<Value>, Value, Value) {
    let get = |path: &str| {
        let (status, reply) = call(address, "GET", path, None, None);
        assert_eq!(status, 200, "{path} {reply}");
        reply
    };
    let health = get("/v1/system/health_check");
    let hashes = ["brain_regions", "cortical_areas", "brain_geometry", "morphologies", "cortical_mappings"];
    let hashes = hashes.iter().map(|part| health[format!("{part}_hash")].clone()).collect();
    let areas = get("/v1/cortical_area/cortical_area_id_list");
    let mut ids: Vec<String> = areas["cortical_ids"].as_array().expect("IDs").iter().map(|id| id.as_str().expect("an ID").to_string()).collect();
    ids.sort();
    let properties = ids
        .iter()
        .map(|id| {
            let body = json!({"cortical_id": id});
            let (status, reply) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&body), None);
            assert_eq!(status, 200, "{reply}");
            reply
        })
        .collect();
    (hashes, properties, get("/v1/modulator/modulators"), get("/v1/burst_engine/simulation_timestep"))
}

#[cfg(feature = "old-formats")]
#[test]
fn the_recorded_edits_repeat_on_a_copy_of_the_brain() {
    let genome = start_genome().to_file_bytes().expect("a genome file");
    let copy = || start_server(StorageGenome::from_file_bytes(&genome).expect("a genome"));
    let (_server, address) = copy();
    let root = loop {
        let health = call(address, "GET", "/v1/system/health_check", None, None).1;
        if !health["brain_regions_root"].is_null() {
            break health["brain_regions_root"].clone();
        }
    };
    let ok = |method: &str, path: &str, body: Value| -> Value {
        let (status, reply) = call(address, method, path, Some(&body), None);
        assert_eq!(status, 200, "{method} {path} {body} {reply}");
        reply
    };
    let (area, custom, mapping) = (
        "/v1/cortical_area/cortical_area",
        "/v1/cortical_area/custom_cortical_area",
        "/v1/cortical_mapping/mapping_properties",
    );
    let (region, rule_path) = ("/v1/region/region", "/v1/morphology/morphology");

    let new_region = |title: &str, x: i32| json!({"title": title, "parent_region_id": root, "coordinate_2d": [x, 0], "coordinate_3d": [x, 0, 0]});
    let holder = ok("POST", region, new_region("P", 50))["region_id"].clone();
    let other = ok("POST", region, new_region("Q", 90))["region_id"].clone();
    let new_area = |name: &str, x: i32, kind: Option<&str>| {
        let mut body = json!({"cortical_name": name, "cortical_dimensions": [2, 2, 1], "coordinates_3d": [x, 0, 0], "brain_region_id": holder});
        if let Some(kind) = kind {
            body["sub_group_id"] = json!(kind);
        }
        ok("POST", custom, body)["cortical_id"].clone()
    };
    let (a, b, m) = (new_area("A", 0, None), new_area("B", 20, None), new_area("M", 40, Some("MEMORY")));
    let rule =
        |name: &str| json!({"morphology_id": name, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false});
    ok("PUT", mapping, json!({"src_cortical_area": a, "dst_cortical_area": m, "mapping_string": [rule("episodic_memory")]}));
    ok("PUT", mapping, json!({"src_cortical_area": b, "dst_cortical_area": a, "mapping_string": [rule("All to All")]}));
    ok("PUT", area, json!({"cortical_id": a, "neuron_fire_threshold": 3.0, "cortical_name": "A2"}));
    let clone = json!({"source_area_id": a, "new_name": "C", "coordinates_3d": [70, 0, 0], "coordinates_2d": [0, 0], "clone_cortical_mapping": true});
    let c = ok("POST", "/v1/cortical_area/clone", clone)["new_area_id"].clone();
    ok("DELETE", "/v1/cortical_mapping/mapping", json!({"src_cortical_area": b, "dst_cortical_area": a}));

    let shape = |offset: i32| json!({"morphology_name": "w", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[offset, 0, 0]]}});
    ok("POST", rule_path, shape(1));
    ok("PUT", rule_path, shape(2));
    ok("PUT", "/v1/morphology/rename", json!({"old_morphology_id": "w", "new_morphology_id": "x"}));
    ok("DELETE", rule_path, json!({"morphology_name": "x"}));
    ok("POST", rule_path, json!({"morphology_name": "y", "morphology_type": "randomizer", "morphology_parameters": {}}));

    ok("PUT", region, json!({"region_id": holder, "title": "P2", "designated_inputs": [b], "port_encoding": {b.as_str().expect("an ID"): {"kind": "Percentage"}}}));
    ok("PUT", region, json!({"region_id": holder, "port_encoding": {b.as_str().expect("an ID"): null}}));
    // An area with no connections, so that no connection crosses the edge of a region when it moves
    let lone = new_area("D", 100, None);
    ok("PUT", "/v1/region/relocate_members", json!({lone.as_str().expect("an ID"): {"parent_region_id": other}}));
    ok("PUT", "/v1/region/change_region_parent", json!({"region_id": other, "parent_region_id": holder}));
    let gate = json!({"type": "synaptic.gate", "magnitude_percent": 50.0, "effect_duration_bursts": 2, "rest_bursts": 1, "graded": false});
    ok("POST", "/v1/modulator/modulator?modulator_id=Kept", gate.clone());
    ok("PUT", "/v1/modulator/modulator?modulator_id=Kept", gate.clone());
    ok("PUT", "/v1/modulator/rename", json!({"old_modulator_id": "Kept", "new_modulator_id": "Renamed"}));
    ok("POST", "/v1/modulator/modulator?modulator_id=Gone", gate);
    ok("DELETE", "/v1/modulator/modulator?modulator_id=Gone", json!({}));
    ok("PUT", "/v1/burst_engine/config", json!({"burst_frequency_hz": 200.0}));

    let unit = |devices: u32| {
        json!({"cortical_id": "imis", "cortical_type": "IPU", "group_id": 0, "device_count": devices, "coordinates_3d": [0, 20, 0],
            "per_device_dimensions": [4, 1, 10], "data_type_configs_by_subunit": {"0": 10}})
    };
    let sensor = ok("POST", area, unit(1))["cortical_id"].clone();
    ok("POST", area, unit(2));
    ok("POST", "/v1/cortical_area/move_groups", json!({"moves": [{"cortical_id": sensor, "group_id": 7}]}));
    ok("DELETE", "/v1/cortical_area/multi/cortical_area", json!({"cortical_ids": [b, m]}));
    ok("DELETE", region, json!({"region_id": other}));

    let (_, page) = call(address, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(page["has_more"], false, "{page}");
    let recorded = page["changes"].as_array().expect("a page");
    let (_other_server, there) = copy();
    // A program of the old interface also says who made a change, which is read past
    let apply = |change: &Value| {
        let mut change = change.clone();
        change["agent_id"] = json!("a program");
        call(there, "POST", "/v1/genome/changes/apply", Some(&change), Some("a program"))
    };
    for change in recorded {
        let (status, reply) = apply(change);
        assert_eq!((status, &reply["status"]), (200, &json!("applied")), "{reply} {change}");
    }
    let start = std::time::Instant::now();
    while brain_as_read(address) != brain_as_read(there) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?}\n{:?}",
            brain_as_read(address),
            brain_as_read(there)
        );
    }
    for change in recorded {
        assert_eq!(apply(change).1, json!({"status": "already_applied", "sequence": null}), "{change}");
    }
    let (_, copied) = call(there, "GET", "/v1/genome/changes?since=0", None, None);
    assert_eq!(copied["latest_sequence"], page["latest_sequence"], "{copied}");
    for (here, repeated) in recorded.iter().zip(copied["changes"].as_array().expect("a page")) {
        assert_eq!((&here["origin"], &repeated["origin"]), (&json!("local"), &json!("replayed")), "{repeated}");
        for same in ["change_id", "group_id", "timestamp_ms"] {
            assert_eq!(here[same], repeated[same], "{same}: {repeated}");
        }
        assert!(repeated.get("agent_id").is_none(), "{repeated}");
    }

    // The same create under another ID doesn't fit, and changes nothing
    let mut again = recorded[0].clone();
    again["change_id"] = json!("00000000-0000-7000-8000-000000000001");
    let (status, reply) = apply(&again);
    assert_eq!(status, 409, "{reply}");
    assert_eq!(reply["message"], "This change history entry can't be repeated in this brain. The brain is unchanged", "{reply}");
    assert_eq!(call(there, "GET", "/v1/genome/changes?since=0", None, None).1["latest_sequence"], copied["latest_sequence"]);
    // Each of the other reasons, under new IDs. The first area was made and is still there, B was deleted, and A has no
    // connection to C
    let of_kind = |kind: &str| recorded.iter().find(|change| change["operation"]["kind"] == kind).expect("recorded").clone();
    let refused = |mut change: Value, id: u8, reason: &str| {
        change["change_id"] = json!(format!("00000000-0000-7000-8000-00000000001{id}"));
        let (status, reply) = apply(&change);
        assert_eq!(status, 409, "{reply}");
        assert_eq!(reply["message"], format!("This change history entry {reason}. The brain is unchanged"), "{reply}");
    };
    refused(of_kind("create_cortical_areas"), 0, "can't be repeated, because this brain already has something with the same name or ID");
    let mut gone = of_kind("update_cortical_area");
    gone["operation"]["cortical_id"] = b.clone();
    refused(gone, 1, "can't be repeated, because something it needs is not in this brain");
    let mut none = of_kind("update_cortical_mapping");
    none["operation"] = json!({"kind": "update_cortical_mapping", "src_area_id": a, "dst_area_id": c, "mapping_data": []});
    refused(none, 2, "changes nothing in this brain");
    assert_eq!(call(there, "GET", "/v1/genome/changes?since=0", None, None).1["latest_sequence"], copied["latest_sequence"]);
    // An ID that is not one of ours can't be read
    again["change_id"] = json!("another");
    assert_eq!(apply(&again).0, 400);
}

/// An entry of an older FEAGI names a leak and rules in the old words. Such an entry is made as those words mean, and one with a setting
/// nobody knows is refused, not made without it
#[cfg(feature = "old-formats")]
#[test]
fn an_entry_in_the_old_words_is_repeated_and_unknown_settings_are_refused() {
    let (_server, address) = start_server(start_genome());
    let root = loop {
        let health = call(address, "GET", "/v1/system/health_check", None, None).1;
        if !health["brain_regions_root"].is_null() {
            break health["brain_regions_root"].clone();
        }
    };
    let ok = |method: &str, path: &str, body: Value| -> Value {
        let (status, reply) = call(address, method, path, Some(&body), None);
        assert_eq!(status, 200, "{method} {path} {body} {reply}");
        reply
    };
    let region = json!({"title": "P", "parent_region_id": root, "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]});
    let holder = ok("POST", "/v1/region/region", region)["region_id"].clone();
    let new_area = |name: &str, x: i32| {
        let body = json!({"cortical_name": name, "cortical_dimensions": [2, 2, 1], "coordinates_3d": [x, 0, 0], "brain_region_id": holder});
        ok("POST", "/v1/cortical_area/custom_cortical_area", body)["cortical_id"].clone()
    };
    let (a, b) = (new_area("A", 0), new_area("B", 20));
    let read = || ok("POST", "/v1/cortical_area/cortical_area_properties", json!({"cortical_id": a}));
    let newest = || {
        let page = call(address, "GET", "/v1/genome/changes?since=0", None, None).1;
        page["changes"].as_array().expect("a page").last().expect("an entry").clone()
    };
    let apply = |id: u8, operation: &Value| {
        let entry = json!({
            "change_id": format!("00000000-0000-7000-8000-0000000000{id:02}"),
            "group_id": "00000000-0000-7000-8000-000000000001",
            "timestamp_ms": 1_700_000_000_000_u64,
            "operation": operation,
        });
        call(address, "POST", "/v1/genome/changes/apply", Some(&entry), None)
    };
    let edit = |changes: Value| json!({"kind": "update_cortical_area", "cortical_id": a, "changes": changes});

    // The block, beside a setting under its old name. What the block leaves out gets the old default
    let leak = edit(json!({"rate_modulated_leak": {"enabled": true, "gain": 0.5}, "firing_threshold": 3.0}));
    let (status, reply) = apply(10, &leak);
    assert_eq!((status, &reply["status"]), (200, &json!("applied")), "{reply}");
    let area = read();
    assert_eq!((&area["neuron_leak_homeostat"]["gain"], &area["neuron_leak_homeostat"]["arm_bursts"]), (&json!(0.5), &json!(500)), "{area}");
    assert_eq!((&area["neuron_leak_homeostat"]["rule"], &area["neuron_fire_threshold"]), (&json!("Proportional"), &json!(3.0)), "{area}");
    // Recorded in the current words, with the area as reading it gives it
    let entry = newest();
    let changes = &entry["operation"]["changes"];
    assert_eq!((&changes["neuron_leak_homeostat"]["gain"], &changes["neuron_fire_threshold"]), (&json!(0.5), &json!(3.0)), "{entry}");
    assert!(changes.get("rate_modulated_leak").is_none(), "{entry}");
    assert_eq!(entry["after"], area, "{entry}");
    assert_eq!(apply(10, &leak).1["status"], "already_applied");

    // A name nobody knows, in the entry or in the block, a word that is none, and a setting only a memory area has.
    let refusals = [
        (json!({"colour": 1, "neuron_fire_threshold": 5.0}), "colour"),
        (json!({"rate_modulated_leak": {"enabled": true, "zebra": 1}}), "rate_modulated_leak.zebra"),
        (json!({"rate_modulated_leak": {"enabled": true, "update_rule": "none"}}), "rate_modulated_leak"),
        (json!({"rate_modulated_leak": "on"}), "rate_modulated_leak"),
        (json!({"temporal_depth": 7}), "temporal_depth"),
    ];
    for (id, (changes, names)) in (20..).zip(refusals) {
        let (status, reply) = apply(id, &edit(changes));
        let message = format!("These can't be changed by editing an area, or are not known: {names}");
        assert_eq!((status, &reply["message"]), (409, &json!(message)), "{reply}");
        assert_eq!(reply["error_data"], json!({"FieldsNotSupported": names}), "{reply}");
    }
    assert_eq!((read(), newest()), (area, entry.clone()), "nothing was made of them");
    // An entry that is held already is not looked into
    assert_eq!(apply(10, &edit(json!({"colour": 1}))).1["status"], "already_applied");

    // Null takes the leak away
    assert_eq!(apply(11, &edit(json!({"rate_modulated_leak": null}))).0, 200);
    assert!(read()["neuron_leak_homeostat"].is_null(), "{}", read());

    let rule = json!({"morphology_id": "projector", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false});
    let mapping = json!({"kind": "update_cortical_mapping", "src_area_id": a, "dst_area_id": b, "mapping_data": [rule]});
    let (status, reply) = apply(12, &mapping);
    assert_eq!((status, &reply["status"]), (200, &json!("applied")), "{reply}");
    assert_eq!(newest()["operation"]["mapping_data"][0]["morphology_id"], "Projector", "{}", newest());
    // The genome has that rule
    let made = json!({"kind": "create_morphology", "morphology_id": "projector", "morphology": {"type": "vectors", "parameters": [[1, 0, 0]]}});
    assert_eq!(apply(13, &made).0, 409);
}
