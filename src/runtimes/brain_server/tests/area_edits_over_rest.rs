//! The real designer brain server, called over HTTP while its bursts run at 1,000 Hz: creating, moving, resizing and deleting cortical
//! areas. Every reply has the fields of the old interface, the lists agree afterwards, and the bursts go on

use super::ports;

use crate::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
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
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{
    ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters,
};
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{KEYS_NOT_OF_MEMORY_AREAS, MEMORY_AREA_KEYS};
use crate::feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use ports::free_address;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;

/// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("response has a status line");
    let text = response.split_once("\r\n\r\n").map(|(_, body)| body.trim().to_string()).unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// The body of a refusal, as the old interface wrote it
fn refusal(code: u16, message: &str) -> Value {
    json!({"code": code, "message": message})
}

fn burst_count(address: SocketAddr) -> u64 {
    let (status, body) = call(address, "GET", "/v1/burst_engine/burst_counter", None);
    assert_eq!(status, 200, "{body}");
    body.as_u64().unwrap()
}

/// That bursts are run, shortly after the call
fn assert_bursting(address: SocketAddr) {
    let before = burst_count(address);
    let start = Instant::now();
    while burst_count(address) < before + 3 {
        assert!(start.elapsed() < Duration::from_secs(5), "the bursts stand still");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn geometry(address: SocketAddr) -> Value {
    let (status, body) = call(address, "GET", "/v1/cortical_area/cortical_area/geometry", None);
    assert_eq!(status, 200, "{body}");
    body
}

/// Where each area starts in the visualization, and the change counter
fn visualization(address: SocketAddr) -> (u64, Value) {
    let (status, body) = call(address, "GET", "/v1/cortical_area/visualization_context", None);
    assert_eq!(status, 200, "{body}");
    (body["change_counter"].as_u64().unwrap(), body["read_start_byte_indexes"].clone())
}

fn assert_visualization_follows_areas(address: SocketAddr) {
    let areas = geometry(address);
    let (_, starts) = visualization(address);
    assert_eq!(starts.as_object().unwrap().len(), areas.as_object().unwrap().len());
    let mut places: Vec<u64> = starts.as_object().unwrap().values().map(|start| start.as_u64().unwrap()).collect();
    places.sort();
    assert_eq!(places[0], 0);
    assert!(places.windows(2).all(|pair| pair[0] < pair[1]), "two areas start in the same place: {places:?}");
}

#[test]
fn areas_are_created_moved_resized_and_deleted_over_http_while_bursts_run() {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    let region = genome.get_inner_brain_regions().keys().next().unwrap().to_uuid_string();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;

    // Waits for the first bursts
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", "/v1/burst_engine/status", None);
        if status == 200 && body["active"] == json!(true) && burst_count(address) > 3 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }
    let areas_before = geometry(address).as_object().unwrap().len();

    // Create
    let create = json!({"cortical_name": "Over HTTP", "cortical_dimensions": [2, 3, 4], "coordinates_3d": [1, 2, 3], "brain_region_id": region});
    let (status, created) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
    println!("POST custom_cortical_area {status} {created}");
    assert_eq!(status, 200);
    assert_eq!(created["message"], "Custom cortical area created successfully");
    let id = created["cortical_id"].as_str().unwrap().to_string();
    assert_eq!(geometry(address).as_object().unwrap().len(), areas_before + 1);
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    // Move, with the position as keys
    let (status, moved) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&json!({"cortical_id": id, "coordinates_3d": {"x": 5, "y": 6, "z": 7}})));
    println!("PUT cortical_area (move) {status} {moved}");
    assert_eq!(status, 200);
    assert_eq!(geometry(address)[&id]["coordinates_3d"], json!([5, 6, 7]));
    assert_bursting(address);

    // Resize, with the dimensions as keys
    let (status, resized) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&json!({"cortical_id": id, "cortical_dimensions": {"x": 4, "y": 4, "z": 4}})));
    println!("PUT cortical_area (resize) {status} {resized}");
    assert_eq!(status, 200);
    assert_eq!(geometry(address)[&id]["cortical_dimensions"], json!([4, 4, 4]));
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    // Resize one of the mapped areas of the genome, and the new one, in one call
    let mapped = geometry(address).as_object().unwrap().iter().find(|(_, area)| area["cortical_name"] == "Marco").map(|(id, _)| id.clone()).unwrap();
    let (status, several) = call(
        address,
        "PUT",
        "/v1/cortical_area/multi/cortical_area",
        Some(&json!({"cortical_id_list": [mapped, id], "cortical_dimensions": [5, 5, 5], "coordinates_3d": [9, 8, 7], id.as_str(): {"cortical_dimensions": [2, 2, 2]}})),
    );
    println!("PUT multi/cortical_area (resize) {status} {several}");
    assert_eq!(status, 200);
    assert_eq!(geometry(address)[&mapped]["cortical_dimensions"], json!([5, 5, 5]));
    assert_eq!(geometry(address)[&id]["cortical_dimensions"], json!([2, 2, 2]));
    assert_eq!(geometry(address)[&mapped]["coordinates_3d"], json!([9, 8, 7]));
    assert_eq!(geometry(address)[&id]["coordinates_3d"], json!([9, 8, 7]));
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    // Errors: a name and the status, and nothing changes
    let before = geometry(address);
    let unknown = "AQDIAAMEBcg=";
    for (method, path, body, wanted) in [
        ("DELETE", "/v1/cortical_area/cortical_area", json!({"cortical_id": unknown}), "No cortical area has that ID"),
        ("DELETE", "/v1/cortical_area/multi/cortical_area", json!({"cortical_ids": []}), "The list is empty"),
        ("DELETE", "/v1/cortical_area/multi/cortical_area", json!({"cortical_ids": [id, unknown]}), "One of the cortical areas doesn't exist"),
        ("PUT", "/v1/cortical_area/cortical_area", json!({"cortical_id": id, "cortical_dimensions": [0, 1, 1]}), "A value is not allowed. Check that every size is a whole number above 0, that the area is not too large, and that the other values are in their allowed range"),
        ("PUT", "/v1/cortical_area/cortical_area", json!({"cortical_id": id, "cortical_dimensions": [3, 3, 3], "neurons_per_voxel": 2}), "Only one neuron per voxel is supported"),
    ] {
        let (status, error) = call(address, method, path, Some(&body));
        println!("{method} {path} {status} {error}");
        assert_eq!((status, &error), (400, &refusal(400, wanted)), "{method} {path}");
        assert_eq!(geometry(address), before);
        assert_bursting(address);
    }

    // A sensor or motor unit, with the numbers of the template, and the keys Brain Visualizer sends along
    let (status, templates) = call(address, "GET", "/v1/genome/cortical_template", None);
    assert_eq!((status, &templates["omot"]["friendly_name"]), (200, &json!("Rotary Motor")), "{templates}");
    let config = &templates["omot"]["subunits"]["0"]["supported_data_types"][0]["config_value"];
    for (path, key) in [("ipu/types", "isvi"), ("opu/types", "omot")] {
        let (status, types) = call(address, "GET", &format!("/v1/cortical_area/{path}"), None);
        assert_eq!((status, &types[key]["structure"]), (200, &json!("asymmetric")), "{types}");
    }
    let unit = json!({
        "cortical_id": "omot", "cortical_type": "OPU", "device_count": 3, "coordinates_3d": [0, 0, 0], "coordinates_2d": [null, null],
        "data_type_configs_by_subunit": {"0": config}, "per_device_dimensions_by_subunit": {"0": [1, 1, 11]}, "neurons_per_voxel": 1, "unit_id": 0, "group_id": 0,
    });
    let (status, made) = call(address, "POST", "/v1/cortical_area/cortical_area", Some(&unit));
    println!("POST cortical_area {status} {made}");
    assert_eq!((status, &made["message"], &made["unit_count"]), (200, &json!("Created 1 cortical areas"), &json!(1)));
    // The old interface had neither, so they are left out if nothing was forgotten
    assert!(made.get("forgotten_memories").is_none() && made.get("resized_twins").is_none(), "{made}");
    let motor = made["cortical_id"].as_str().unwrap().to_string();
    assert_eq!(call(address, "GET", "/v1/cortical_area/opu", None), (200, json!([motor])));
    assert_eq!(geometry(address)[&motor]["cortical_dimensions"], json!([3, 1, 11]));
    let (status, wider) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&json!({"cortical_id": motor, "dev_count": 5})));
    assert_eq!(status, 200, "{wider}");
    assert_eq!(geometry(address)[&motor]["cortical_dimensions"], json!([5, 1, 11]));
    let (status, refused) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&json!({"cortical_id": motor, "cortical_dimensions": [6, 1, 11]})));
    let mut wanted = refusal(400, "A width of 6 can't be shared evenly by 5 channels");
    wanted["error_data"] = json!({"ChannelsDontDivideWidth": {"width": 6, "channels": 5}});
    assert_eq!((status, refused), (400, wanted));

    // The keys Studio sends to resize, where the size of the area comes along with that of a channel
    let studio = |total: [u32; 3]| json!({"cortical_id": motor, "dimensions": total, "cortical_dimensions_per_device": [1, 1, 11], "dev_count": 4});
    let (status, refused) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&studio([5, 1, 11])));
    assert_eq!((status, refused), (400, refusal(400, "The width of the area must be the width of one channel times the number of channels. Height and depth must be the same as for one channel")));
    let (status, resized) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&studio([4, 1, 11])));
    assert_eq!(status, 200, "{resized}");
    assert_eq!(geometry(address)[&motor]["cortical_dimensions"], json!([4, 1, 11]));

    // To another group. The ID stays, unlike in the old core
    let (status, moved) = call(address, "POST", "/v1/cortical_area/move_groups", Some(&json!({"requester_agent_id": "a program", "moves": [{"cortical_id": motor, "group_id": 7}]})));
    println!("POST move_groups {status} {moved}");
    assert_eq!((status, moved), (200, json!({"moved": [{"old_id": motor, "new_id": motor}]})));
    let (_, properties) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&json!({"cortical_id": motor})));
    assert_eq!(properties["group_id"], json!(7), "{properties}");
    let (status, refused) = call(address, "POST", "/v1/cortical_area/move_groups", Some(&json!({"moves": [{"cortical_id": id, "group_id": 7}]})));
    assert_eq!((status, refused), (409, refusal(409, "One of the areas is not of a sensor or motor unit")));

    // Settings that only memory areas have, and a name that could be edited
    let memory = json!({"cortical_id": motor, "cortical_name": "Renamed", "neuron_init_lifespan": 9, "temporal_depth": 3});
    let (status, refused) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&memory));
    println!("PUT cortical_area (memory settings) {status} {refused}");
    let mut wanted = refusal(400, "These settings can't be changed here, or don't exist: neuron_init_lifespan, temporal_depth");
    wanted["error_data"] = json!({"FieldsNotSupported": "neuron_init_lifespan, temporal_depth"});
    assert_eq!((status, refused), (400, wanted));
    assert_ne!(geometry(address)[&motor]["cortical_name"], "Renamed");
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    // Delete one, then several, one of them twice
    let (status, deleted) = call(address, "DELETE", "/v1/cortical_area/cortical_area", Some(&json!({"cortical_id": id})));
    println!("DELETE cortical_area {status} {deleted}");
    assert_eq!((status, &deleted), (200, &json!({"message": "Cortical area deleted", "modulators_without_driver": null})));
    assert!(geometry(address).get(&id).is_none());
    assert_visualization_follows_areas(address);
    let mut names: Vec<String> = Vec::new();
    for _ in 0..2 {
        let (status, created) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
        assert_eq!(status, 200, "{created}");
        names.push(created["cortical_id"].as_str().unwrap().to_string());
    }
    let (status, deleted) = call(address, "DELETE", "/v1/cortical_area/multi/cortical_area", Some(&json!({"cortical_ids": [names[0], names[1], names[0]]})));
    println!("DELETE multi/cortical_area {status} {deleted}");
    assert_eq!(status, 200);
    assert_eq!(deleted, json!({"message": "Deleted 2 cortical areas", "cortical_ids": format!("{}, {}", names[0], names[1]), "modulators_without_driver": null}));
    let after = geometry(address);
    assert!(after.get(&names[0]).is_none() && after.get(&names[1]).is_none());
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The call that deletes a mapping, and Power named in requests, against the real server while its bursts run
#[test]
fn a_mapping_is_deleted_over_http_and_power_can_be_named_in_a_request() {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", "/v1/burst_engine/status", None);
        if status == 200 && body["active"] == json!(true) && burst_count(address) > 3 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }
    const POWER: &str = "X19fcG93ZXI=";
    let pairs = |address| -> Vec<(String, String)> {
        let (status, list) = call(address, "GET", "/v1/cortical_mapping/mapping_list", None);
        assert_eq!(status, 200, "{list}");
        list.as_array().unwrap().iter().map(|pair| (pair[0].as_str().unwrap().to_string(), pair[1].as_str().unwrap().to_string())).collect()
    };
    let before = pairs(address);
    println!("mappings: {before:?}");
    let (_, from_power) = before.iter().find(|(source, _)| source == POWER).expect("power has a mapping").clone();
    let (from, to) = before.iter().find(|(source, _)| source != POWER).expect("a mapping between other areas").clone();

    // Power named in a request is read: it answered 400 before
    let (status, rules) = call(address, "POST", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": POWER, "dst_cortical_area": from_power})));
    println!("POST mapping_properties (power) {status} {rules}");
    assert_eq!(status, 200, "{rules}");
    assert_eq!(rules.as_array().unwrap().len(), 1);
    let (status, afferents) = call(address, "POST", "/v1/cortical_mapping/efferents", Some(&json!({"cortical_area": POWER})));
    assert_eq!(status, 200, "{afferents}");
    assert_eq!(afferents["cortical_areas"], json!([from_power]));

    // A mapping is deleted, with the reply of the old interface. The old interface names its fields in the URL query
    let (status, deleted) = call(address, "DELETE", &format!("/v1/cortical_mapping/mapping?src_cortical_area={from}&dst_cortical_area={to}"), None);
    println!("DELETE mapping {status} {deleted}");
    assert_eq!(status, 200, "{deleted}");
    assert_eq!(
        deleted,
        json!({"message": format!("Cortical mapping deleted from {from} to {to}"), "src_cortical_area": from, "dst_cortical_area": to, "synapse_count": 0, "modulators_without_driver": null})
    );
    let after = pairs(address);
    assert_eq!(after.len() + 1, before.len());
    assert!(!after.contains(&(from.clone(), to.clone())) && after.contains(&(POWER.to_string(), from_power.clone())));
    let (status, rules) = call(address, "POST", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to})));
    assert_eq!((status, &rules), (200, &json!([])));
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    // A pair that has no mapping is answered as a deleted one, as in the old interface, and changes nothing
    let (status, again) = call(address, "DELETE", "/v1/cortical_mapping/mapping", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to})));
    println!("DELETE mapping (again) {status} {again}");
    assert_eq!((status, again["synapse_count"].clone()), (200, json!(0)));
    assert_eq!(pairs(address), after);

    // An area that does not exist
    let unknown = "AQDIAAMEBcg=";
    for body in [json!({"src_cortical_area": unknown, "dst_cortical_area": to}), json!({"src_cortical_area": from, "dst_cortical_area": unknown})] {
        let (status, error) = call(address, "DELETE", "/v1/cortical_mapping/mapping", Some(&body));
        println!("DELETE mapping (unknown area) {status} {error}");
        assert_eq!((status, &error), (400, &refusal(400, "A cortical area does not exist")));
        assert_eq!(pairs(address), after);
    }

    // The query form with an unknown area or a missing field
    let (status, error) = call(address, "DELETE", &format!("/v1/cortical_mapping/mapping?src_cortical_area={unknown}&dst_cortical_area={to}"), None);
    assert_eq!((status, &error), (400, &refusal(400, "A cortical area does not exist")));
    let (status, error) = call(address, "DELETE", &format!("/v1/cortical_mapping/mapping?src_cortical_area={from}"), None);
    println!("DELETE mapping (query, missing field) {status} {error}");
    assert_eq!(status, 400);
    assert_eq!(pairs(address), after);

    // Power as the source of the mapping that goes
    let (status, deleted) = call(address, "DELETE", "/v1/cortical_mapping/mapping", Some(&json!({"src_cortical_area": POWER, "dst_cortical_area": from_power})));
    println!("DELETE mapping (power) {status} {deleted}");
    assert_eq!(status, 200, "{deleted}");
    assert_eq!(deleted["message"], format!("Cortical mapping deleted from {POWER} to {from_power}"));
    assert!(pairs(address).iter().all(|(source, _)| source != POWER));
    assert_bursting(address);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The call that replaces the rules of a mapping, against the real server while its bursts run
#[test]
fn the_rules_of_a_mapping_are_replaced_over_http_and_what_the_genome_cannot_hold_is_refused() {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", "/v1/burst_engine/status", None);
        if status == 200 && body["active"] == json!(true) && burst_count(address) > 3 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }
    const POWER: &str = "X19fcG93ZXI=";
    let (status, list) = call(address, "GET", "/v1/cortical_mapping/mapping_list", None);
    assert_eq!(status, 200, "{list}");
    let pairs: Vec<(String, String)> = list.as_array().unwrap().iter().map(|pair| (pair[0].as_str().unwrap().to_string(), pair[1].as_str().unwrap().to_string())).collect();
    let (from, to) = pairs.iter().find(|(source, _)| source != POWER).expect("a mapping between other areas").clone();
    let rule = |changes: Value| {
        let mut rule = json!({
            "morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false,
            "plasticity_constant": 1, "ltp_multiplier": 1, "ltd_multiplier": 1, "plasticity_window": 30, "synaptic_delay_bursts": 1
        });
        for (key, value) in changes.as_object().unwrap() {
            rule[key] = value.clone();
        }
        rule
    };
    let rules_of = |address| -> Vec<(String, f64)> {
        let (status, rules) = call(address, "POST", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to})));
        assert_eq!(status, 200, "{rules}");
        let mut rules: Vec<(String, f64)> =
            rules.as_array().unwrap().iter().map(|rule| (rule["morphology_id"].as_str().unwrap().to_string(), rule["postSynapticCurrent_multiplier"].as_f64().unwrap())).collect();
        rules.sort_by(|a, b| a.partial_cmp(b).unwrap());
        rules
    };
    let stored = rules_of(address);
    println!("stored: {stored:?}");

    // Two rules replace the stored one, and the same two again change nothing
    let body = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": [rule(json!({"postSynapticCurrent_multiplier": -1.5})), rule(json!({}))]});
    let (status, updated) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body));
    println!("PUT mapping_properties {status} {updated}");
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["message"], format!("Cortical mapping properties updated successfully from {from} to {to}"));
    assert!(updated["synapse_count"].as_u64().unwrap() > 0 && updated["src_region"].is_null() && updated["dst_region"].is_null());
    assert_eq!(rules_of(address), vec![("All to All".to_string(), -1.5), ("All to All".to_string(), 1.0)]);
    let (status, again) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body));
    assert_eq!(status, 200);
    // The same again is applied in place, and is the same otherwise
    assert_eq!((again["apply_mode"].clone(), updated["apply_mode"].clone()), (json!("in_place"), json!("rebuilt")));
    assert_eq!((again["message"].clone(), again["synapse_count"].clone()), (updated["message"].clone(), updated["synapse_count"].clone()));
    assert_bursting(address);

    // What the genome can't hold is refused by name, and the rules stay as they were
    for (changes, name) in [
        (json!({"synaptic_delay_bursts": 256}), "synaptic_delay_bursts must be from 1 to 255"),
        (json!({"morphology_scalar": [2, 1, 1]}), "morphology_scalar must be [1, 1, 1]: the genome can't hold other scalars yet"),
        (json!({"plasticity_flag": true, "plasticity_mode": "fancy"}), "plasticity_mode must be off or stdp (any case) or absent: the genome holds no other kind of learning"),
        (json!({"plasticity_mode": "rstdp"}), "plasticity_mode must not be rstdp: the genome can't hold reward gated learning yet"),
        (json!({"reward_source_area": POWER}), "reward_source_area, punishment_source_area and classifier_instance_reward must be absent: they are not applied at runtime"),
        (json!({"morphology_id": "no such rule"}), "These connection settings can't be used between these two cortical areas. Check the connectivity rule and its values"),
    ] {
        let refused = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": [rule(changes.clone())]});
        let (status, error) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&refused));
        println!("PUT mapping_properties ({changes}) {status} {error}");
        assert_eq!((status, &error), (400, &refusal(400, name)));
        assert_eq!(rules_of(address), vec![("All to All".to_string(), -1.5), ("All to All".to_string(), 1.0)]);
    }
    // An unknown area
    let unknown = "AQDIAAMEBcg=";
    let (status, error) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": unknown, "dst_cortical_area": to, "mapping_string": [rule(json!({}))]})));
    assert_eq!((status, &error), (400, &refusal(400, "One of the cortical areas doesn't exist")));

    // An empty list takes the mapping away
    let (status, emptied) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": []})));
    println!("PUT mapping_properties (empty) {status} {emptied}");
    assert_eq!(status, 200, "{emptied}");
    assert_eq!(emptied["synapse_count"], 0);
    assert!(rules_of(address).is_empty());
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// Brain Visualizer's own body for a connection that doesn't learn: exactly five keys per rule, over real HTTP
#[test]
fn a_rule_with_only_the_keys_bv_sends_is_accepted_over_http() {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", "/v1/burst_engine/status", None);
        if status == 200 && body["active"] == json!(true) && burst_count(address) > 3 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }
    let (status, list) = call(address, "GET", "/v1/cortical_mapping/mapping_list", None);
    assert_eq!(status, 200, "{list}");
    let (from, to) = {
        let pair = &list.as_array().unwrap()[0];
        (pair[0].as_str().unwrap().to_string(), pair[1].as_str().unwrap().to_string())
    };
    let rule = json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 2.5, "plasticity_flag": false, "synaptic_delay_bursts": 1});
    let body = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": [rule]});
    let (status, updated) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body));
    println!("PUT mapping_properties {status} {updated}");
    assert_eq!(status, 200, "{updated}");
    let (status, rules) = call(address, "POST", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to})));
    assert_eq!(status, 200, "{rules}");
    let rules = rules.as_array().unwrap();
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert_eq!(rules[0]["morphology_id"], "All to All");
    assert_eq!(rules[0]["postSynapticCurrent_multiplier"], 2.5);
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// Starts the real designer brain server with the essentials genome, and waits for its bursts
fn start_server() -> (DesignerBrainServerWorker, SocketAddr) {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    start_server_with(GenomeBuilder::init_essentials_genome(frequency).export_as_storage_genome_lite())
}

fn start_server_with(genome: GenomeStorageLite<FIQ>) -> (DesignerBrainServerWorker, SocketAddr) {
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", "/v1/burst_engine/status", None);
        if status == 200 && body["active"] == json!(true) && burst_count(address) > 3 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }
    (brain, address)
}

/// Rules that learn over HTTP, with the body Brain Visualizer sends: a learning PUT, a PUT that changes only the window and keeps the synapses,
/// the way the Studio Trainer changes one setting (rules from the area properties, sent whole, `apply_mode` read, the area properties read
/// again), and a refusal with status 400
#[test]
fn rules_that_learn_are_replaced_over_http_and_only_plasticity_settings_keep_the_synapses() {
    const POWER: &str = "X19fcG93ZXI=";
    let (mut brain, address) = start_server();
    let (_, list) = call(address, "GET", "/v1/cortical_mapping/mapping_list", None);
    let pairs: Vec<(String, String)> = list.as_array().unwrap().iter().map(|pair| (pair[0].as_str().unwrap().to_string(), pair[1].as_str().unwrap().to_string())).collect();
    let (from, to) = pairs.iter().find(|(source, _)| source != POWER).expect("a mapping between other areas").clone();
    let put = |rules: Value| call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": rules})));
    // The text of the body, as Brain Visualizer writes it: decimals for the whole numbers
    let bv: Value = serde_json::from_str(r#"[{"ltd_multiplier":1.0,"ltp_multiplier":2.0,"morphology_id":"All to All","morphology_scalar":[1,1,1],"plasticity_constant":5.0,"plasticity_flag":true,"plasticity_window":3,"postSynapticCurrent_multiplier":1.0,"synaptic_delay_bursts":1}]"#).unwrap();

    let (status, learned) = put(bv.clone());
    println!("PUT mapping_properties (learning) {status} {learned}");
    assert_eq!(status, 200, "{learned}");
    assert_eq!(learned["apply_mode"], "rebuilt");
    let synapses = learned["synapse_count"].as_u64().unwrap();
    assert!(synapses > 0);

    // The window alone
    let mut window = bv.clone();
    window[0]["plasticity_window"] = json!(9);
    let (status, changed) = put(window);
    println!("PUT mapping_properties (window) {status} {changed}");
    assert_eq!(status, 200, "{changed}");
    assert_eq!((changed["apply_mode"].clone(), changed["synapse_count"].clone()), (json!("in_place"), json!(synapses)));
    let (_, again) = put(bv.clone());
    assert_eq!(again["apply_mode"], "in_place");

    // What the Trainer does: the fields it may change, the rules of the source area from the area properties, one setting changed, every rule
    // sent whole, then the rules read again
    let (status, schema) = call(address, "GET", "/v1/cortical_mapping/rule_schema", None);
    println!("GET rule_schema {status} {schema}");
    assert_eq!(status, 200, "{schema}");
    assert_eq!(schema["fields"]["plasticity_window"], json!({"type": "integer", "min": 1.0, "max": 32767.0, "default": null, "plasticity_only": true}));
    let read = || -> Value {
        let (status, area) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&json!({"cortical_id": from})));
        assert_eq!(status, 200, "{area}");
        assert_eq!(area["cortical_id"], json!(from));
        area["properties"]["cortical_mapping_dst"][&to].clone()
    };
    for (key, value) in [("plasticity_window", json!(5)), ("plasticity_constant", json!(7)), ("ltp_multiplier", json!(3)), ("ltd_multiplier", json!(2)), ("plasticity_eta", json!(0.1)), ("max_weight", json!(0.1)), ("plasticity_mode", json!("off")), ("plasticity_mode", json!("stdp"))] {
        let mut rules = read();
        rules[0][key] = value.clone();
        let (status, reply) = put(rules);
        println!("trainer: {key} = {value}: {status} {reply}");
        assert_eq!(status, 200, "{key}: {reply}");
        assert_eq!(reply["apply_mode"], "in_place", "{key}");
        assert_eq!(reply["synapse_count"], json!(synapses), "{key}");
        let stored = read()[0].clone();
        println!("trainer: {key} reads back {}", stored[key]);
        if key == "plasticity_mode" && value == json!("stdp") {
            // After mode off the rule reads back with plasticity_flag false, and the flag decides. So a mode of stdp alone does not switch
            // learning on again: a client has to send both
            assert_eq!((stored["plasticity_flag"].clone(), stored[key].clone()), (json!(false), json!("off")));
            // With the flag as well, learning is on again
            let mut rules = read();
            rules[0]["plasticity_flag"] = json!(true);
            rules[0]["plasticity_mode"] = json!("stdp");
            let (status, reply) = put(rules);
            assert_eq!((status, reply["apply_mode"].clone()), (200, json!("in_place")));
            assert_eq!((read()[0]["plasticity_flag"].clone(), read()[0]["plasticity_mode"].clone()), (json!(true), json!("stdp")));
        } else {
            assert_eq!(stored[key], value, "{key} reads back as written (flag {})", stored["plasticity_flag"]);
        }
    }

    // A refusal is a 400 with the name of the field, and changes nothing
    let mut refused = bv.clone();
    refused[0]["plasticity_window"] = json!(0);
    let (status, error) = put(refused);
    assert_eq!((status, &error), (400, &refusal(400, "plasticity_window must be a whole number of bursts from 1 to 32767, as 3 or 3.0")));
    let (status, error) = put(json!([{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true, "synaptic_delay_bursts": 1}]));
    println!("PUT mapping_properties (left out) {status} {error}");
    assert_eq!(status, 200, "numbers left out keep the stored ones: {error}");
    // With nothing stored there is nothing to keep it from
    let (status, emptied) = put(json!([]));
    assert_eq!((status, emptied["apply_mode"].clone()), (200, json!("rebuilt")));
    let (status, error) = put(json!([{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 4.0, "plasticity_flag": true, "synaptic_delay_bursts": 1}]));
    assert_eq!((status, &error), (400, &refusal(400, "plasticity_constant was left out of a connection that learns, and no stored connection from the same area to the same area with the same morphology_id learns or is switched off, to keep it from")));
    assert_bursting(address);
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// Regions are made, changed, filled, nested and deleted with the bodies Brain Visualizer and the MCP server send. The bursts are never touched,
/// unless areas are deleted with their region
#[test]
fn regions_are_made_changed_moved_and_deleted_over_http() {
    let (mut brain, address) = start_server();
    let regions = || call(address, "GET", "/v1/region/regions_members", None).1;
    let find = |title: &str| {
        let regions = regions();
        regions.as_object().unwrap().iter().find(|(_, region)| region["title"] == json!(title)).map(|(id, region)| (id.clone(), region.clone())).expect("the region is there")
    };
    let parent_of = |id: &str| regions()[id]["parent_region_id"].clone();
    let root = regions().as_object().unwrap().iter().find(|(_, region)| region["parent_region_id"].is_null()).unwrap().0.clone();

    // As the MCP server makes one, and as Brain Visualizer does
    let (status, outer) = call(address, "POST", "/v1/region/region", Some(&json!({"title": " Outer ", "parent_region_id": root, "region_type": "Undefined", "coordinate_2d": [1, 2], "coordinate_3d": [3, 4, 5]})));
    println!("POST region {status} {outer}");
    assert_eq!((status, &outer["title"], &outer["parent_region_id"], &outer["areas"]), (200, &json!("Outer"), &json!(root), &json!([])));
    let outer = outer["region_id"].as_str().unwrap().to_string();
    let area = |region: &str| {
        let body = json!({"cortical_name": "A", "cortical_dimensions": [2, 2, 2], "coordinates_3d": [0, 0, 0], "brain_region_id": region});
        let (status, made) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&body));
        assert_eq!(status, 200, "{made}");
        made["cortical_id"].as_str().unwrap().to_string()
    };
    let moved = area(&outer);
    let (status, inner) = call(address, "POST", "/v1/region/region", Some(&json!({"title": "Inner", "parent_region_id": outer, "coordinates_2d": [0, 0], "coordinates_3d": [0, 0, 0], "areas": [moved], "regions": []})));
    assert_eq!((status, &inner["areas"]), (200, &json!([moved])), "{inner}");
    let inner = inner["region_id"].as_str().unwrap().to_string();
    assert_eq!(parent_of(&inner), json!(outer));
    assert_eq!(regions()[&outer]["areas"], json!([]));
    assert_eq!(geometry(address)[&moved]["parent_region_id"], json!(inner));

    // Cloned, with the body Brain Visualizer sends
    let mut clone = json!({"source_area_id": moved, "new_name": "B", "coordinates_3d": [5, 5, 5], "coordinates_2d": [1, 1], "parent_region_id": inner, "clone_cortical_mapping": true});
    let (status, cloned) = call(address, "POST", "/v1/cortical_area/clone", Some(&clone));
    println!("POST clone {status} {cloned}");
    assert_eq!(status, 200);
    let cloned = cloned["new_area_id"].as_str().unwrap().to_string();
    assert_eq!((&geometry(address)[&cloned]["cortical_name"], &geometry(address)[&cloned]["parent_region_id"]), (&json!("B"), &json!(inner)));
    clone["parent_region_id"] = json!(outer);
    assert_eq!(call(address, "POST", "/v1/cortical_area/clone", Some(&clone)), (400, refusal(400, "parent_region_id is not the region of the source area, where the clone goes")));
    assert_eq!(call(address, "DELETE", "/v1/cortical_area/cortical_area", Some(&json!({"cortical_id": cloned}))).0, 200);

    // Changed. A blank title is no change
    let (status, edited) = call(address, "PUT", "/v1/region/region", Some(&json!({"region_id": inner, "title": "Nested", "description": "Words", "coordinates_3d": [7, 8, 9]})));
    assert_eq!((status, edited), (200, json!({"message": "Brain region updated", "region_id": inner})));
    assert_eq!(call(address, "PUT", "/v1/region/region", Some(&json!({"region_id": inner, "title": " "}))).0, 200);
    let (id, nested) = find("Nested");
    assert_eq!((id, &nested["description"], &nested["coordinate_3d"]), (inner.clone(), &json!("Words"), &json!([7, 8, 9])));

    // Moved: a region and an area at once, then only a position in the other form of the body
    let (status, both) = call(address, "PUT", "/v1/region/relocate_members", Some(&json!({
        &inner: {"parent_region_id": root, "coordinate_2d": [10, 11]},
        &moved: {"parent_region_id": outer, "coordinate_2d": [12, 13]},
    })));
    println!("PUT relocate_members {status} {both}");
    assert_eq!((status, &both["message"]), (200, &json!("Updated 2 objects")));
    assert_eq!(parent_of(&inner), json!(root));
    assert_eq!((&regions()[&inner]["coordinate_2d"], &regions()[&outer]["areas"]), (&json!([10, 11]), &json!([moved])));
    let (status, position) = call(address, "PUT", "/v1/region/relocate_members", Some(&json!({"regions": {&inner: {"coordinate_3d": [1, 1, 1]}}})));
    assert_eq!((status, position), (200, json!({"message": "Updated 1 objects", "region_ids": inner, "notices": [], "violations": []})));
    assert_eq!((&regions()[&inner]["coordinate_3d"], parent_of(&inner)), (&json!([1, 1, 1]), json!(root)));

    // What can't be done is refused, and nothing changes
    let before = regions();
    let unknown = "01890000-0000-7000-8000-000000000000";
    for (method, path, body, wanted) in [
        ("POST", "region", json!({"title": " ", "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]}), refusal(400, "The title is blank")),
        ("POST", "region", json!({"title": "X", "region_id": inner, "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]}), refusal(400, "A circuit with this `region_id` already exists")),
        ("POST", "region", json!({"title": "X", "parent_region_id": unknown, "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]}), refusal(400, "The circuit in `parent_region_id` doesn't exist")),
        ("POST", "region", json!({"title": "X", "parent_region_id": inner, "regions": [inner], "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]}), refusal(400, "A circuit can't be inside itself")),
        ("PUT", "region", json!({"region_id": unknown, "title": "X"}), refusal(400, "This circuit doesn't exist. Choose another one. The brain is unchanged")),
        ("PUT", "region", json!({"region_id": inner, "title": "X", "colour": "red"}), refusal(400, "A brain can't store this setting of a circuit yet. It can store: title, description, coordinate_2d, coordinate_3d, designated_inputs, designated_outputs, port_encoding and region_type")),
        ("PUT", "relocate_members", json!({}), refusal(400, "The request is empty")),
        ("PUT", "relocate_members", json!({&inner: {}}), refusal(400, "An entry has none of parent_region_id, coordinate_2d and coordinate_3d")),
        ("PUT", "relocate_members", json!({unknown: {"coordinate_2d": [0, 0]}}), refusal(400, "One of the circuits or cortical areas doesn't exist")),
        ("PUT", "relocate_members", json!({&root: {"parent_region_id": inner}}), refusal(400, "The main circuit can't be moved or deleted")),
        ("PUT", "relocate_members", json!({&moved: {"parent_region_id": root}}), refusal(400, &format!("Cortical area {moved} can't be in the main circuit. Move it to another circuit first, or delete the circuit with everything in it"))),
        // Each is fine alone, but not both
        ("PUT", "relocate_members", json!({&inner: {"parent_region_id": outer}, &outer: {"parent_region_id": inner}}), refusal(400, "A circuit can't be inside itself")),
        // The area would have to go to the root region
        ("DELETE", "region", json!({"region_id": outer}), refusal(400, &format!("Cortical area {moved} can't be in the main circuit. Move it to another circuit first, or delete the circuit with everything in it"))),
        ("DELETE", "region", json!({"region_id": root}), refusal(400, "The main circuit can't be moved or deleted")),
        ("DELETE", "region_and_members", json!({"region_id": root}), refusal(400, "The main circuit can't be moved or deleted")),
        ("DELETE", "region_and_members", json!({"region_id": unknown}), refusal(404, "This circuit doesn't exist. Choose another one. The brain is unchanged")),
    ] {
        let (status, error) = call(address, method, &format!("/v1/region/{path}"), Some(&body));
        println!("{method} {path} {status} {error}");
        let mut shown = error.clone();
        shown.as_object_mut().map(|fields| fields.remove("error_data"));
        assert_eq!((json!(status), &shown), (wanted["code"].clone(), &wanted), "{method} {path} {body}");
        assert_eq!(regions(), before);
    }
    assert_bursting(address);

    // Deleted: what was in it goes up one level
    assert_eq!(call(address, "PUT", "/v1/region/relocate_members", Some(&json!({&inner: {"parent_region_id": outer}, &moved: {"parent_region_id": inner}}))).0, 200);
    let (status, deleted) = call(address, "DELETE", "/v1/region/region", Some(&json!({"id": inner})));
    assert_eq!((status, deleted), (200, json!({"message": "Brain region deleted", "region_id": inner})));
    assert!(regions().get(&inner).is_none());
    assert_eq!((&regions()[&outer]["areas"], &geometry(address)[&moved]["parent_region_id"]), (&json!([moved]), &json!(outer)));

    // Deleted with everything in it, two levels deep
    let (_, deep) = call(address, "POST", "/v1/region/region", Some(&json!({"title": "Deep", "parent_region_id": outer, "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]})));
    let deep = deep["region_id"].as_str().unwrap().to_string();
    let deep_area = area(&deep);
    let (status, deleted) = call(address, "DELETE", "/v1/region/region_and_members", Some(&json!({"region_id": outer})));
    println!("DELETE region_and_members {status} {deleted}");
    assert_eq!((status, deleted), (200, json!({"message": "Brain region and its members deleted", "region_id": outer})));
    for id in [&outer, &deep] {
        assert!(regions().get(id).is_none());
    }
    for id in [&moved, &deep_area] {
        assert!(geometry(address).get(id).is_none());
    }
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The lists and counts Studio and the MCP server read, and holding the bursts, in the shapes those programs read
#[test]
fn the_brain_is_listed_counted_and_held_over_http() {
    let (mut brain, address) = start_server();
    let connectome = |path: &str| {
        let (status, body) = call(address, "GET", &format!("/v1/connectome/{path}"), None);
        assert_eq!(status, 200, "{path}: {body}");
        body
    };
    let unit = json!({"cortical_id": "omot", "cortical_type": "OPU", "device_count": 2, "coordinates_3d": [0, 0, 0], "data_type_configs_by_subunit": {"0": 5}});
    let (status, made) = call(address, "POST", "/v1/cortical_area/cortical_area", Some(&unit));
    assert_eq!(status, 200, "{made}");
    let motor = made["cortical_id"].as_str().unwrap().to_string();

    let areas = geometry(address);
    let list = connectome("cortical_areas/list/detailed");
    assert_eq!(list.as_object().unwrap().len(), areas.as_object().unwrap().len());
    let (_, properties) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&json!({"cortical_id": motor})));
    assert_eq!(list[&motor], properties);
    let types = connectome("cortical_area/list/types");
    assert_eq!(types, json!({"mot": {"title": types["mot"]["title"], "cortical_ids": [motor], "group_ids": [0]}}));

    // The list the Trainer draws its settings from, for every area and for one
    let schema = |query: &str| call(address, "GET", &format!("/v1/cortical_area/parameter_schema{query}"), None);
    let (status, every_area) = schema("");
    assert_eq!(status, 200, "{every_area}");
    let escaped = motor.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
    let (status, of_motor) = schema(&format!("?cortical_id={escaped}"));
    assert_eq!(status, 200, "{of_motor}");
    // Those of memory areas are not among those of a motor area
    let keys_of = |schema: &Value, with_memory: bool| -> Vec<Value> {
        schema["parameters"].as_array().unwrap().iter().filter(|parameter| with_memory || parameter["category"] != "Memory Tunables").map(|parameter| parameter["key"].clone()).collect()
    };
    assert_eq!(keys_of(&of_motor, true), keys_of(&every_area, false));
    assert_eq!(keys_of(&every_area, true).len() - keys_of(&every_area, false).len(), 6);
    let channels = of_motor["parameters"].as_array().unwrap().iter().find(|parameter| parameter["key"] == "dev_count").unwrap();
    assert_eq!(channels["current_value"], 2);
    println!("parameter_schema has {} bytes", every_area.to_string().len());
    assert_eq!(schema("?cortical_id=Y19fX19fX18%3D").0, 400);

    let voxels: u64 = areas.as_object().unwrap().values().map(|area| area["cortical_dimensions"].as_array().unwrap().iter().map(|side| side.as_u64().unwrap()).product::<u64>()).sum();
    let stats = connectome("stats");
    assert_eq!(stats, json!({"neuron_count": voxels, "cortical_area_count": areas.as_object().unwrap().len()}));
    assert!(connectome("synapse_count").as_i64().unwrap() > 0);
    let (_, pairs) = call(address, "GET", "/v1/cortical_mapping/mapping_list", None);
    let mapped: usize = connectome("properties/mappings").as_object().unwrap().values().map(|to| to.as_array().unwrap().len()).sum();
    assert_eq!(mapped, pairs.as_array().unwrap().len());

    // Studio takes any answer to this one as a sign that FEAGI is alive
    let version = json!(env!("CARGO_PKG_VERSION"));
    assert_eq!(call(address, "GET", "/v1/system/version", None), (200, json!(version)));
    assert_eq!(call(address, "GET", "/v1/system/versions", None), (200, json!({"feagi": version})));

    for (hold, held, resume, resumed) in [
        ("hold", None, "resume", None),
        ("control", Some(json!({"action": "pause"})), "control", Some(json!({"action": "resume"}))),
        ("stop", None, "start", None),
    ] {
        let (status, answer) = call(address, "POST", &format!("/v1/burst_engine/{hold}"), held.as_ref());
        println!("POST {hold} {status} {answer}");
        assert_eq!(status, 200);
        let count = burst_count(address);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(burst_count(address), count);
        let (status, answer) = call(address, "POST", &format!("/v1/burst_engine/{resume}"), resumed.as_ref());
        println!("POST {resume} {status} {answer}");
        assert_eq!(status, 200);
        assert_bursting(address);
    }
    assert_eq!(call(address, "POST", "/v1/burst_engine/control", Some(&json!({"action": "other"}))).0, 400);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The health check gives the numbers of the running brain, the same as the calls that list them, and follows every edit
#[test]
fn the_health_check_gives_the_real_numbers_and_follows_edits() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap()).export_as_storage_genome_lite();
    let region = genome.get_inner_brain_regions().keys().next().unwrap().to_uuid_string();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let started_after = milliseconds_since_1970();
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let health = || {
        let (status, body) = call(address, "GET", "/v1/system/health_check", None);
        assert_eq!(status, 200, "{body}");
        body
    };

    // Until the genome is loaded nothing is made up
    let start = Instant::now();
    let first = loop {
        let body = health();
        if body["genome_state"] == "loaded" && body["burst_engine"] == json!(true) {
            break body;
        }
        if body["genome_state"] == "loading" {
            assert_eq!((&body["genome_loading"], &body["brain_readiness"], &body["cortical_area_count"]), (&json!(true), &json!(false), &json!(null)));
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the brain never got ready: {body}");
        std::thread::sleep(Duration::from_millis(5));
    };
    println!("GET health_check {first}");
    assert_eq!((&first["genome_availability"], &first["brain_readiness"], &first["genome_loading"]), (&json!(true), &json!(true), &json!(false)));
    let session = first["feagi_session"].as_u64().unwrap();
    assert!((started_after..=milliseconds_since_1970()).contains(&session));
    let loaded_at = first["genome_timestamp"].as_u64().unwrap();
    assert!((started_after / 1000..=milliseconds_since_1970() / 1000).contains(&loaded_at));
    assert!(session / 1000 <= loaded_at);
    assert!((first["simulation_timestep"].as_f64().unwrap() - 0.001).abs() < 1e-9);
    let (_, members) = call(address, "GET", "/v1/region/regions_members", None);
    let root = first["brain_regions_root"].as_str().unwrap();
    assert!(members.to_string().contains(root) && root != region, "{members}");

    let assert_agrees_with_lists = |body: &Value| {
        let (_, stats) = call(address, "GET", "/v1/connectome/stats", None);
        let (_, synapses) = call(address, "GET", "/v1/connectome/synapse_count", None);
        assert_eq!((&body["neuron_count"], &body["cortical_area_count"]), (&stats["neuron_count"], &stats["cortical_area_count"]));
        assert_eq!(body["synapse_count"], synapses);
    };
    assert_agrees_with_lists(&first);
    assert!(first["synapse_count"].as_i64().unwrap() > 0);

    // The check right after an edit has it already
    let create = json!({"cortical_name": "Counted", "cortical_dimensions": [2, 3, 4], "coordinates_3d": [1, 2, 3], "brain_region_id": region});
    let (status, created) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
    assert_eq!(status, 200, "{created}");
    let after = health();
    assert_eq!(after["cortical_area_count"].as_i64().unwrap(), first["cortical_area_count"].as_i64().unwrap() + 1);
    assert_eq!(after["neuron_count"].as_i64().unwrap(), first["neuron_count"].as_i64().unwrap() + 24);
    assert_agrees_with_lists(&after);
    let (status, rate) = call(address, "POST", "/v1/burst_engine/simulation_timestep", Some(&json!({"simulation_timestep": 0.02})));
    assert_eq!(status, 200, "{rate}");
    assert!((health()["simulation_timestep"].as_f64().unwrap() - 0.02).abs() < 1e-9);

    // Paused, the engine is still alive and the brain ready
    assert_eq!(call(address, "POST", "/v1/burst_engine/hold", None).0, 200);
    let paused = health();
    assert_eq!((&paused["burst_engine"], &paused["brain_readiness"]), (&json!(true), &json!(true)));
    assert_eq!((&paused["feagi_session"], &paused["genome_num"], &paused["genome_timestamp"]), (&first["feagi_session"], &first["genome_num"], &first["genome_timestamp"]));

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The essentials genome with one more region: an area that is an input port of it, one that is an output port, and a memory area that is
/// an input port, in this order
fn genome_with_ported_areas() -> (GenomeStorageLite<FIQ>, [String; 3]) {
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap());
    let root = *builder.get_root_region_id();
    let named = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let region = builder.add_brain_region(named("Ported"), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let mut interconnect = |name: &str| {
        let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
            FIQ,
            <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
        >();
        generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([2, 2, 1, 1]));
        let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator);
        let spawning = CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ());
        builder.add_cortical_area_with_spawning_request(named(name), Default::default(), region, spawning).unwrap()
    };
    let (fed, feeding) = (interconnect("Fed"), interconnect("Feeding"));
    let memory_request = CSTProcessingMemory::new_default_spawning_request_for::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(());
    let memory = builder.add_cortical_area_with_spawning_request(named("memory"), Default::default(), region, memory_request).unwrap();
    builder.set_region_ports(region, RegionPorts::new(vec![fed, memory], vec![feeding], Vec::new())).unwrap();
    let ids = [fed, feeding, memory].map(|id| id.to_base_64().to_string());
    (builder.export_as_storage_genome_lite(), ids)
}

/// Programs ask for the unit they need each time they start, at the size they need. An area of another size is resized and its
/// connections are made again, unless memories would be forgotten
#[test]
fn asking_for_a_unit_that_exists_resizes_it_and_remakes_its_connections() {
    // The areas the units connect to are in the genome, as they are connected across the edge of their region, so have to be its ports
    let (genome, [fed, feeding, memory_area]) = genome_with_ported_areas();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    assert_bursting(address);

    for (key, cortical_type) in [("imis", "IPU"), ("omis", "OPU")] {
        let ask = |devices: u32, size: [u32; 3]| {
            let unit = json!({
                "cortical_id": key, "cortical_type": cortical_type, "group_id": 0, "device_count": devices, "coordinates_3d": [0, 0, 0],
                "per_device_dimensions": size, "data_type_configs_by_subunit": {"0": 10},
            });
            call(address, "POST", "/v1/cortical_area/cortical_area", Some(&unit))
        };
        let (status, made) = ask(1, [4, 1, 10]);
        assert_eq!(status, 200, "{made}");
        let id = made["cortical_id"].as_str().unwrap();
        let (from, to) = if cortical_type == "IPU" { (id, fed.as_str()) } else { (feeding.as_str(), id) };
        let rule = json!([{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false}]);
        let mapping = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": rule});
        let (status, mapped) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&mapping));
        assert_eq!((status, &mapped["synapse_count"]), (200, &json!(160)), "{mapped}");

        let state = || {
            let (_, synapses) = call(address, "GET", "/v1/connectome/synapse_count", None);
            let (_, areas) = call(address, "GET", "/v1/connectome/cortical_areas/list/detailed", None);
            (synapses, areas)
        };
        // The connection is 4 synapses for each neuron of the unit area
        let synapses = || state().0.as_u64().unwrap();
        let unit_area = || {
            let areas = state().1;
            areas[id].clone()
        };
        let others = synapses() - 160;
        let name = unit_area()["cortical_name"].clone();
        let wanted_type = if cortical_type == "IPU" { "sensory" } else { "motor" };
        let (_, geometry) = call(address, "GET", "/v1/cortical_area/cortical_area/geometry", None);
        assert_eq!((&unit_area()["cortical_type"], &geometry[id]["cortical_type"]), (&json!(wanted_type), &json!(wanted_type)));
        let (_, properties) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&json!({"cortical_id": id})));
        let (_, many) = call(address, "POST", "/v1/cortical_area/multi/cortical_area_properties", Some(&json!({"cortical_id_list": [id]})));
        assert_eq!(made["areas"][0]["area_type"], json!(cortical_type), "{made}");
        assert_eq!(properties["area_type"], json!(cortical_type), "{properties}");
        assert_eq!(many[id]["area_type"], json!(cortical_type), "{many}");
        assert_eq!(unit_area()["area_type"], json!(cortical_type));
        // What was read is taken when sent back, and the core's word is refused, for one area and for one of several
        let core_word = if cortical_type == "IPU" { "Sensory" } else { "Motor" };
        for (area_type, wanted) in [(cortical_type, 200), (core_word, 400)] {
            let keys = json!({"area_type": area_type, "cortical_type": wanted_type});
            let mut one = keys.clone();
            one["cortical_id"] = json!(id);
            let (status, reply) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&one));
            assert_eq!(status, wanted, "{reply}");
            let several = json!({"cortical_id_list": [id], id: keys});
            let (status, reply) = call(address, "PUT", "/v1/cortical_area/multi/cortical_area", Some(&several));
            assert_eq!(status, wanted, "{reply}");
        }
        // The last one is as large as the first was, but split among two devices
        for (devices, per_device, size) in [(1, [2, 1, 5], [2, 1, 5]), (1, [8, 1, 10], [8, 1, 10]), (2, [2, 1, 10], [4, 1, 10])] {
            let (status, resized) = ask(devices, per_device);
            println!("POST {key} of another size {status} {resized}");
            let wanted = json!({"message": "Created 0 cortical areas, resized 1", "cortical_id": id, "cortical_ids": id, "unit_count": 1, "areas": []});
            assert_eq!((status, resized), (200, wanted));
            assert_eq!(synapses() - others, u64::from(size.iter().product::<u32>()) * 4);
            let area = unit_area();
            assert_eq!((&area["cortical_dimensions"], &area["dev_count"], &area["cortical_name"]), (&json!(size), &json!(devices), &name), "{area}");
        }
        let before = state();
        let (status, again) = ask(2, [2, 1, 10]);
        println!("POST {key} again {status} {again}");
        assert_eq!(
            (status, again),
            (200, json!({"message": "Created 0 cortical areas", "cortical_id": "", "cortical_ids": "", "unit_count": 0, "areas": []})),
        );
        assert_eq!(state(), before);

        // A unit area a memory area learns from is not resized, as the memories would be forgotten
        if cortical_type == "IPU" {
            let rule = json!([{"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false}]);
            let mapping = json!({"src_cortical_area": id, "dst_cortical_area": memory_area, "mapping_string": rule});
            let (status, mapped) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&mapping));
            assert_eq!(status, 200, "{mapped}");
            let before = state();
            let (status, refused) = ask(1, [2, 1, 5]);
            println!("POST {key} with memories {status} {refused}");
            let message = refused["message"].as_str().unwrap_or_default();
            assert_eq!(status, 400, "{refused}");
            assert!(message.contains(id.trim_matches('"')) && message.contains("Changing the size would erase all memories"), "{refused}");
            assert_eq!(state(), before);
        }
    }

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

const CHANGE_HASHES: [&str; 5] = ["brain_regions_hash", "cortical_areas_hash", "brain_geometry_hash", "morphologies_hash", "cortical_mappings_hash"];

/// The hashes of the health check say which part of the genome an edit changed, so that other programs read it again. Nothing else
/// changes them
#[test]
fn the_health_check_says_which_part_of_the_genome_changed() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap()).export_as_storage_genome_lite();
    let region = genome.get_inner_brain_regions().keys().next().unwrap().to_uuid_string();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let hashes = || {
        let (_, body) = call(address, "GET", "/v1/system/health_check", None);
        CHANGE_HASHES.map(|name| body[name].as_u64())
    };
    let start = Instant::now();
    while hashes().contains(&None) {
        assert!(start.elapsed() < Duration::from_secs(60), "the brain never got ready");
        std::thread::sleep(Duration::from_millis(5));
    }
    let first = hashes();
    // Exact as a 64 bit floating point number, and never the 0 that means not known
    assert!(first.iter().flatten().all(|hash| (1..1 << 53).contains(hash)), "{first:?}");
    let mut before = first;
    let mut changes = |what: &str, method: &str, path: &str, body: Value, wanted: &[&str]| {
        let (status, reply) = call(address, method, path, Some(&body));
        assert_eq!(status, 200, "{what}: {reply}");
        let after = hashes();
        let changed: Vec<&str> = (0..CHANGE_HASHES.len()).filter(|&index| before[index] != after[index]).map(|index| CHANGE_HASHES[index]).collect();
        assert_eq!(changed, wanted, "{what}");
        before = after;
        reply
    };

    let create = json!({"cortical_name": "Watched", "cortical_dimensions": [2, 3, 4], "coordinates_3d": [1, 2, 3], "brain_region_id": region});
    let created = changes("a new area", "POST", "/v1/cortical_area/custom_cortical_area", create, &["brain_regions_hash", "cortical_areas_hash", "brain_geometry_hash"]);
    let id = created["cortical_id"].as_str().unwrap().to_string();
    let area = |changes: Value| {
        let mut body = changes;
        body["cortical_id"] = json!(id);
        body
    };
    let path = "/v1/cortical_area/cortical_area";
    changes("a name", "PUT", path, area(json!({"cortical_name": "Renamed"})), &["cortical_areas_hash"]);
    changes("the same name", "PUT", path, area(json!({"cortical_name": "Renamed"})), &[]);
    changes("a threshold", "PUT", path, area(json!({"neuron_fire_threshold": 2.5})), &["cortical_areas_hash"]);
    changes("a position", "PUT", path, area(json!({"coordinates_3d": [7, 8, 9]})), &["brain_geometry_hash"]);
    changes("a size", "PUT", path, area(json!({"cortical_dimensions": [3, 3, 3]})), &["brain_geometry_hash"]);
    let rule = json!([{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false}]);
    let mapping = |rules: Value| json!({"src_cortical_area": id, "dst_cortical_area": id, "mapping_string": rules});
    changes("a mapping", "PUT", "/v1/cortical_mapping/mapping_properties", mapping(rule), &["cortical_mappings_hash"]);
    changes("no mapping", "PUT", "/v1/cortical_mapping/mapping_properties", mapping(json!([])), &["cortical_mappings_hash"]);
    let morphology = json!({"morphology_name": "Next", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[1, 0, 0]]}});
    changes("a morphology", "POST", "/v1/morphology/morphology", morphology, &["morphologies_hash"]);
    changes("a region", "PUT", "/v1/region/region", json!({"region_id": region, "title": "Renamed"}), &["brain_regions_hash"]);
    changes("a rate", "POST", "/v1/burst_engine/simulation_timestep", json!({"simulation_timestep": 0.002}), &[]);

    // A memory area, with a twin and learned synapses: without a change, two health checks give the same hashes
    let create = json!({"cortical_name": "Memory", "cortical_dimensions": [1, 1, 1], "coordinates_3d": [9, 2, 3], "brain_region_id": region, "sub_group_id": "MEMORY"});
    let (status, memory) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
    assert_eq!(status, 200, "{memory}");
    let memory = memory["cortical_id"].as_str().unwrap().to_string();
    // Two of each, as a map of one entry has only one order
    let create = json!({"cortical_name": "Second", "cortical_dimensions": [2, 2, 1], "coordinates_3d": [12, 2, 3], "brain_region_id": region});
    let (status, second) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
    assert_eq!(status, 200, "{second}");
    let second = second["cortical_id"].as_str().unwrap().to_string();
    for (source, destination, rule, plastic) in [
        (&id, &memory, "episodic_memory", false),
        (&second, &memory, "episodic_memory", false),
        (&memory, &id, "associative_memory", true),
        (&memory, &second, "associative_memory", true),
    ] {
        let rules = json!([{"morphology_id": rule, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": plastic,
            "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 5, "synaptic_delay_bursts": 1}]);
        let body = json!({"src_cortical_area": source, "dst_cortical_area": destination, "mapping_string": rules});
        let (status, reply) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body));
        assert_eq!(status, 200, "{rule}: {reply}");
    }
    let synapses = || call(address, "GET", "/v1/system/health_check", None).1["synapse_count"].as_u64();
    let start = Instant::now();
    while synapses().is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the learned synapses were never counted");
        std::thread::sleep(Duration::from_millis(5));
    }
    let first = hashes();
    for _ in 0..8 {
        assert_eq!(hashes(), first);
    }
    // What a memory area says it plays and has learned is no setting, so an edit that names it is refused like any such key
    let read = properties(address, &memory);
    for key in ["memory_twin_areas", "associative_mappings"] {
        let named = &read["properties"][key];
        assert!(named.is_object(), "{read}");
        assert_eq!(edit_area(address, &json!({"cortical_id": memory, key: named})), (400, not_supported(key)));
    }
    assert_eq!(edit_area(address, &json!({"cortical_id": memory, "properties": read["properties"]})), (400, not_supported("properties")));

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

fn milliseconds_since_1970() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

/// Stopping learning, giving weights back their start and the counts of a memory area, with the paths and the keys of the old interface
#[test]
fn learning_is_stopped_and_reset_and_a_memory_area_tells_what_it_holds_over_http() {
    let (mut brain, address) = start_server();
    let region = call(address, "GET", "/v1/region/regions_members", None).1.as_object().unwrap().iter().find(|(_, region)| !region["parent_region_id"].is_null()).map(|(id, _)| id.clone()).unwrap();
    let create = |body: Value| {
        let (status, made) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&body));
        assert_eq!(status, 200, "{made}");
        made["cortical_id"].as_str().unwrap().to_string()
    };
    let from = create(json!({"cortical_name": "From", "cortical_dimensions": [2, 1, 1], "coordinates_3d": [0, 0, 0], "brain_region_id": region}));
    let to = create(json!({"cortical_name": "To", "cortical_dimensions": [3, 1, 1], "coordinates_3d": [9, 0, 0], "brain_region_id": region}));
    let memory = create(json!({"cortical_name": "Memory", "cortical_dimensions": [1, 1, 1], "coordinates_3d": [0, 9, 0], "brain_region_id": region, "sub_group_id": "MEMORY"}));
    let rule = json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 4.0, "plasticity_flag": true, "plasticity_constant": 1.0,
        "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1});
    let mapping = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": [rule]});
    let (status, body) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&mapping));
    assert_eq!(status, 200, "{body}");

    // IDs in a query, with the characters of base 64 that a URL can't hold as they are
    let query = |id: &str| id.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
    let frozen = json!({"src_cortical_area": from, "dst_cortical_area": to, "frozen": true});
    assert_eq!(call(address, "PUT", "/v1/cortical_mapping/plasticity_frozen", Some(&frozen)), (200, frozen.clone()));
    let path = format!("/v1/cortical_mapping/plasticity_frozen?src_cortical_area={}&dst_cortical_area={}", query(&from), query(&to));
    assert_eq!(call(address, "GET", &path, None), (200, frozen));
    let area_frozen = json!({"cortical_area": memory, "frozen": true});
    assert_eq!(call(address, "PUT", "/v1/cortical_area/learning_frozen", Some(&area_frozen)), (200, area_frozen));
    assert_eq!(call(address, "GET", "/v1/connectome/learning_frozen", None), (200, json!({"memory_areas": [memory], "mappings": [[from, to]]})));

    let (status, reset) = call(address, "PUT", "/v1/cortical_mapping/reset_weights", Some(&json!({"src_cortical_area": from, "dst_cortical_area": to})));
    assert_eq!((status, reset), (200, json!({"src_cortical_area": from, "dst_cortical_area": to, "synapses_reset": 6, "weight": 4.0})));
    let (status, reset) = call(address, "PUT", "/v1/cortical_area/reset_weights", Some(&json!({"area_list": [to]})));
    assert_eq!((status, reset), (200, json!({"results": [{"cortical_id": to, "mappings_reset": 1, "synapses_reset": 6}]})));

    let (status, reset) = call(address, "PUT", "/v1/cortical_area/reset", Some(&json!({"area_list": [to, memory]})));
    assert_eq!((status, &reset["message"], reset["results"].as_array().map(Vec::len)), (200, &json!("ok"), Some(2)), "{reset}");
    assert_bursting(address);
    assert_ne!(call(address, "PUT", "/v1/cortical_area/reset", Some(&json!({"area_list": []}))).0, 200);
    assert_ne!(call(address, "PUT", "/v1/cortical_area/reset", Some(&json!({"area_list": ["AAAAAAAAAAA="]}))).0, 200);

    let (status, detail) = call(address, "GET", &format!("/v1/cortical_area/memory?cortical_id={}&page=0&page_size=20", query(&memory)), None);
    assert_eq!((status, &detail["total_memory_neuron_ids"], &detail["page_size"]), (200, &json!(0), &json!(20)), "{detail}");
    let (status, detail) = call(address, "GET", &format!("/v1/cortical_area/memory?cortical_id={}", query(&memory)), None);
    assert_eq!((status, &detail["page_size"], &detail["memories"]), (200, &json!(20), &json!([])), "{detail}");
    let (status, refused) = call(address, "GET", &format!("/v1/connectome/memory_neuron?cortical_id={}&number=1", query(&memory)), None);
    assert!(status != 200 && refused["message"] == json!("The area has not formed a memory with that number"), "{status} {refused}");

    // A connection that the memory area makes itself: added, changed and deleted
    let mut learned = json!({"src_cortical_area": memory, "dst_cortical_area": to, "mapping_string": [{"morphology_id": "associative_memory",
        "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true, "plasticity_constant": 1.0,
        "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1}]});
    for (window, mode) in [(3, "rebuilt"), (6, "in_place")] {
        learned["mapping_string"][0]["plasticity_window"] = json!(window);
        let (status, body) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&learned));
        assert_eq!((status, &body["apply_mode"]), (200, &json!(mode)), "{body}");
        let (_, map) = call(address, "GET", "/v1/cortical_area/cortical_map_detailed", None);
        assert_eq!(map[&memory][&to][0]["plasticity_window"], json!(window), "{map}");
    }
    learned["mapping_string"][0]["plasticity_flag"] = json!(false);
    let (status, body) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&learned));
    assert_eq!((status, body), (400, refusal(400, "plasticity_flag must be true for the rule associative_memory. To stop its learning, use plasticity_frozen")));
    learned["mapping_string"] = json!([]);
    assert_eq!(call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&learned)).0, 200);
    assert!(call(address, "GET", "/v1/cortical_area/cortical_map_detailed", None).1[&memory].is_null());

    // A source of the memory area is only resized with a go, and the refusal says what would be forgotten
    let input = json!({"src_cortical_area": from, "dst_cortical_area": memory, "mapping_string": [{"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1],
        "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "synaptic_delay_bursts": 1}]});
    let (status, body) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&input));
    assert_eq!(status, 200, "{body}");
    let mut resize = json!({"cortical_id": from, "cortical_dimensions": [4, 1, 1]});
    let (status, refused) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&resize));
    assert_eq!((status, &refused["message"]), (400, &json!("Changing the size would erase all memories in 1 memory areas. The brain is unchanged. To erase them, send the request again with forget_memories")), "{refused}");
    let listed = &refused["error_data"]["ResizeForgetsMemories"]["memory_areas"];
    assert_eq!((&listed[0]["cortical_id"], &listed[0]["memories"]), (&json!(memory), &json!(0)), "{refused}");
    resize["forget_memories"] = json!(true);
    let (status, body) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&resize));
    assert_eq!((status, &body["resized_twins"], &body["forgotten_memories"]), (200, &json!([body["resized_twins"][0]]), &json!([{"cortical_id": memory, "memories": 0}])), "{body}");
    assert_visualization_follows_areas(address);
    assert_bursting(address);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// Programs written for the old core name its connectivity rules. A name stands for the built in rule that connects as the old
/// one did, and between sizes where the old one paired other voxels it is refused
#[test]
fn the_old_names_of_the_connectivity_rules_are_taken() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap()).export_as_storage_genome_lite();
    let region = genome.get_inner_brain_regions().keys().next().unwrap().to_uuid_string();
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
        data_folder: None, built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    assert_bursting(address);

    let area = |name: &str, size: [u32; 3]| {
        let custom = json!({"cortical_name": name, "cortical_dimensions": size, "coordinates_3d": [1, 2, 3], "brain_region_id": region});
        let (status, made) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&custom));
        assert_eq!(status, 200, "{made}");
        made["cortical_id"].as_str().unwrap().to_string()
    };
    let (from, to, smaller) = (area("from", [32, 2, 1]), area("to", [32, 2, 1]), area("smaller", [14, 2, 1]));
    // The request as the old core takes it
    let map = |to: &str, name: &str| {
        let rule = json!([{"morphology_id": name, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false}]);
        let mapping = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": rule});
        call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&mapping))
    };

    for name in ["sweeper", "first_to_last", "last_to_first", "rotator_z", "tile", "transpose_yz", "projector"] {
        let (status, mapped) = map(&to, name);
        assert_eq!(status, 200, "{name} {mapped}");
    }
    assert_eq!(map(&to, "projector").1["synapse_count"], json!(64));
    let pair = json!({"src_cortical_area": from, "dst_cortical_area": to});
    let (_, read) = call(address, "POST", "/v1/cortical_mapping/mapping_properties", Some(&pair));
    assert_eq!(read[0]["morphology_id"], json!("Projector"), "{read}");

    let named = json!({"morphology_name": "projector"});
    let (status, properties) = call(address, "POST", "/v1/morphology/morphology_properties", Some(&named));
    assert_eq!((status, &properties["morphology_name"]), (200, &json!("projector")), "{properties}");
    let (status, usage) = call(address, "POST", "/v1/morphology/morphology_usage", Some(&named));
    assert_eq!((status, usage), (200, json!([[from, to]])));

    // Between 32 and 14 the old projector paired other voxels, and these have no built in rule
    let before = call(address, "GET", "/v1/connectome/synapse_count", None);
    for (to, name) in [(&smaller, "projector"), (&to, "block_to_block"), (&to, "randomizer"), (&to, "all_to_0-0-0")] {
        assert_eq!(map(to, name), (400, refusal(400, "These connection settings can't be used between these two cortical areas. Check the connectivity rule and its values")), "{name}");
    }
    assert_eq!(call(address, "GET", "/v1/connectome/synapse_count", None), before);
    // Under its own name the rule of the new core connects any sizes
    assert_eq!(map(&smaller, "Projector").0, 200);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// More learned mappings than the engine gives in one answer: the read that waits and the health check, which doesn't, count them all
#[test]
fn learned_synapse_counts_go_past_one_reply() {
    const POWER: &str = "X19fcG93ZXI=";
    // One more than a page of 128 would do; 12 memory areas toward 11 areas
    const MEMORIES: usize = 12;
    const DESTINATIONS: usize = 11;
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap()).export_as_storage_genome_lite();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        advertised_addresses: Default::default(),
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        auto_create_missing_cortical_areas: true,
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
    };
    let mut brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let health = || call(address, "GET", "/v1/system/health_check", None).1;
    let start = Instant::now();
    while health()["synapse_count"].as_u64().is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the brain never got ready");
        std::thread::sleep(Duration::from_millis(5));
    }
    // An area of the essentials brain that Power already fires, and the region it is in, where the new areas go
    let (_, pairs) = call(address, "GET", "/v1/cortical_mapping/mapping_list", None);
    let fed = pairs.as_array().unwrap().iter().find(|pair| pair[0] == json!(POWER)).expect("power has a mapping")[1].clone();
    let (_, members) = call(address, "GET", "/v1/region/regions_members", None);
    let region = members.as_object().unwrap().iter()
        .find(|(_, region)| region["areas"].as_array().is_some_and(|areas| areas.contains(&fed)))
        .expect("it is in a region").0.clone();
    let source = fed.as_str().unwrap().to_string();
    let area = |name: String, column: usize, memory: bool| {
        let mut create = json!({"cortical_name": name, "cortical_dimensions": [1, 1, 1], "coordinates_3d": [column * 3, 20, 0], "brain_region_id": region});
        if memory {
            create["sub_group_id"] = json!("MEMORY");
        }
        let (status, reply) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
        assert_eq!(status, 200, "{reply}");
        reply["cortical_id"].as_str().unwrap().to_string()
    };
    let map = |source: &str, destination: &str, rule: &str, plastic: bool| {
        let rules = json!([{"morphology_id": rule, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": plastic,
            "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 5, "synaptic_delay_bursts": 1}]);
        let body = json!({"src_cortical_area": source, "dst_cortical_area": destination, "mapping_string": rules});
        let (status, reply) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body));
        assert_eq!(status, 200, "{rule}: {reply}");
    };
    // The source fires every destination in each burst, so each memory area holds one memory with one synapse to each
    let destinations: Vec<String> = (0..DESTINATIONS).map(|number| area(format!("To {number}"), number + 1, false)).collect();
    for destination in &destinations {
        map(&source, destination, "All to All", false);
    }
    let wired = call(address, "GET", "/v1/connectome/synapse_count", None).1.as_u64().unwrap();
    let memories: Vec<String> = (0..MEMORIES).map(|number| area(format!("Memory {number}"), number + 20, true)).collect();
    for memory in &memories {
        map(&source, memory, "episodic_memory", false);
        for destination in &destinations {
            map(memory, destination, "associative_memory", true);
        }
    }
    let wanted = wired + (MEMORIES * DESTINATIONS) as u64;

    // Only health checks from here, which take what they asked for before and wait for nothing
    let start = Instant::now();
    let mut held = 0;
    while held < 20 {
        let count = health()["synapse_count"].as_u64();
        held = if count == Some(wanted) { held + 1 } else { 0 };
        assert!(start.elapsed() < Duration::from_secs(60), "health gives {count:?}, not {wanted}");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The reads that wait
    assert_eq!(call(address, "GET", "/v1/connectome/synapse_count", None).1, json!(wanted));
    for memory in &memories {
        let (status, reply) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&json!({"cortical_id": memory})));
        assert_eq!(status, 200, "{reply}");
        let learned = reply["properties"]["associative_mappings"].as_object().unwrap();
        assert_eq!(learned.len(), DESTINATIONS, "{reply}");
        assert!(learned.values().all(|mapping| mapping["synapse_count"] == json!(1)), "{reply}");
    }

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The old name of each rule, with the one it has now
const RULE_NAMES: [(&str, &str); 9] = [
    ("projector", "Projector"),
    ("transpose_xy", "Transpose XY"),
    ("transpose_yz", "Transpose YZ"),
    ("transpose_xz", "Transpose XZ"),
    ("last_to_first", "Last to First"),
    ("first_to_last", "First to Last"),
    ("sweeper", "Sweeper"),
    ("tile", "Tile"),
    ("rotator_z", "Rotator Z"),
];

/// New areas of these sizes
fn areas_of_sizes<const COUNT: usize>(address: SocketAddr, sizes: [[u32; 3]; COUNT]) -> [String; COUNT] {
    let regions = call(address, "GET", "/v1/region/regions_members", None).1;
    // Not in the root region, which takes no custom areas
    let region = regions.as_object().unwrap().iter().find(|(_, region)| !region["parent_region_id"].is_null()).unwrap().0;
    let mut place = 0;
    sizes.map(|size| {
        place += 40;
        let custom = json!({"cortical_name": format!("area {place}"), "cortical_dimensions": size, "coordinates_3d": [place, 2, 3], "brain_region_id": region});
        let (status, made) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&custom));
        assert_eq!(status, 200, "{made}");
        made["cortical_id"].as_str().unwrap().to_string()
    })
}

fn map_with(address: SocketAddr, from: &str, to: &str, names: &[&str]) -> (u16, Value) {
    let rule = |name: &&str| json!({"morphology_id": name, "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false});
    let rules: Vec<Value> = names.iter().map(rule).collect();
    let mapping = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": rules});
    call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&mapping))
}

/// The names of the rules between two areas
fn mapped_names(address: SocketAddr, from: &str, to: &str) -> Vec<String> {
    let pair = json!({"src_cortical_area": from, "dst_cortical_area": to});
    let (status, rules) = call(address, "POST", "/v1/cortical_mapping/mapping_properties", Some(&pair));
    assert_eq!(status, 200, "{rules}");
    rules.as_array().unwrap().iter().map(|rule| rule["morphology_id"].as_str().unwrap().to_string()).collect()
}

/// Every old name makes the connections of the rule it stands for, and is refused between sizes where the old rule paired other voxels
#[test]
fn every_old_rule_name_connects_as_its_rule_or_is_refused() {
    let (mut brain, address) = start_server();
    let [from, same, flat, turned, deep] = areas_of_sizes(address, [[32, 2, 1], [32, 2, 1], [14, 2, 1], [2, 14, 1], [1, 2, 14]]);
    let invalid = (400, refusal(400, "These connection settings can't be used between these two cortical areas. Check the connectivity rule and its values"));

    for (old, now) in RULE_NAMES {
        let (status, by_old) = map_with(address, &from, &same, &[old]);
        assert_eq!(status, 200, "{old}: {by_old}");
        assert_eq!(mapped_names(address, &from, &same), [now], "{old}");
        // The same connections stay
        let (status, by_now) = map_with(address, &from, &same, &[now]);
        assert_eq!((status, &by_now["synapse_count"], &by_now["apply_mode"]), (200, &by_old["synapse_count"], &json!("in_place")), "{old}");
    }

    // 32 voxels scaled to 14 along the axis the rule scales
    for (old, now, to) in [
        ("projector", "Projector", &flat),
        ("transpose_yz", "Transpose YZ", &flat),
        ("transpose_xy", "Transpose XY", &turned),
        ("transpose_xz", "Transpose XZ", &deep),
    ] {
        assert_eq!(map_with(address, &from, to, &[old]), invalid, "{old}");
        // One that is refused refuses the rest
        assert_eq!(map_with(address, &from, to, &["sweeper", old]), invalid, "{old}");
        assert!(mapped_names(address, &from, to).is_empty(), "{old}");
        assert_eq!(map_with(address, &from, to, &[now]).0, 200, "{now}");
        assert_eq!(map_with(address, &from, to, &[]).0, 200);
    }
    // The other rules scale nothing, so their sizes don't matter
    for (old, now) in &RULE_NAMES[4..] {
        let by_old = map_with(address, &from, &flat, &[old]);
        assert_eq!(map_with(address, &from, &flat, &[]).0, 200);
        assert_eq!(by_old, map_with(address, &from, &flat, &[now]), "{old}");
    }
    // An area that is gone is refused as such, not for the name
    let gone = json!({"cortical_id": deep});
    assert_eq!(call(address, "DELETE", "/v1/cortical_area/cortical_area", Some(&gone)).0, 200);
    let (status, refused) = map_with(address, &from, &deep, &["projector"]);
    assert_eq!((status, refused), (400, refusal(400, "One of the cortical areas doesn't exist")));

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// Each call that names a rule answers for the old name as for the current one. Only a read says the name that was asked for
#[test]
fn every_rule_call_takes_the_old_names() {
    let (mut brain, address) = start_server();
    let [from, to] = areas_of_sizes(address, [[4, 4, 1], [4, 4, 1]]);
    let vectors = json!({"vectors": [[0, 0, 0]]});
    let new_rule = |name: &str| json!({"morphology_name": name, "morphology_type": "vectors", "morphology_parameters": vectors});
    let (status, made) = call(address, "POST", "/v1/morphology/morphology", Some(&new_rule("mine")));
    assert_eq!(status, 200, "{made}");
    let (_, listed) = call(address, "GET", "/v1/morphology/morphology_list", None);

    for (old, now) in RULE_NAMES {
        assert_eq!(map_with(address, &from, &to, &[old]).0, 200, "{old}");
        let named = |name: &str| json!({"morphology_name": name});
        let read = |name: &str| call(address, "POST", "/v1/morphology/morphology_properties", Some(&named(name)));
        let (status, mut expected) = read(now);
        assert_eq!((status, &expected["morphology_name"]), (200, &json!(now)));
        expected["morphology_name"] = json!(old);
        assert_eq!(read(old), (200, expected.clone()));
        assert_eq!(call(address, "GET", &format!("/v1/morphology/info/{old}"), None), (200, expected));
        let usage = call(address, "POST", "/v1/morphology/morphology_usage", Some(&named(old)));
        assert_eq!(usage, (200, json!([[from, to]])), "{old}");

        let rename = |from: &str, to: &str| json!({"old_morphology_id": from, "new_morphology_id": to});
        for (method, path, by_old, by_now) in [
            ("PUT", "morphology", new_rule(old), new_rule(now)),
            ("DELETE", "morphology", named(old), named(now)),
            ("PUT", "rename", rename(old, "other"), rename(now, "other")),
            ("PUT", "rename", rename("mine", &format!(" {old} ")), rename("mine", now)),
            ("PUT", "rename", rename("missing", old), rename("missing", now)),
            ("POST", "morphology", new_rule(old), new_rule(now)),
        ] {
            let path = format!("/v1/morphology/{path}");
            let (status, reply) = call(address, method, &path, Some(&by_old));
            assert!(status >= 400, "{method} {path} {by_old}: {reply}");
            assert_eq!((status, reply), call(address, method, &path, Some(&by_now)), "{method} {path} {by_old}");
        }
    }
    assert_eq!(call(address, "GET", "/v1/morphology/morphology_list", None), (200, listed));

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// A rule of the genome's own that has an old name is the one that is meant
#[test]
fn a_rule_of_the_genome_with_an_old_name_comes_first() {
    let mut genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap());
    let metadata = GenomeObjectMetadata { name: "projector".to_string(), description: String::new() };
    genome
        .add_connectivity_rule_with_typed_parameters::<ConnectivityRuleMapperRandomizer<FIQ>>(metadata, ConnectivityRuleRandomizerParameters { seed: 1 }, None)
        .unwrap();
    let (mut brain, address) = start_server_with(genome.export_as_storage_genome_lite());
    let [from, to] = areas_of_sizes(address, [[32, 2, 1], [14, 2, 1]]);

    let (status, mapped) = map_with(address, &from, &to, &["projector"]);
    assert_eq!(status, 200, "{mapped}");
    assert_eq!(mapped_names(address, &from, &to), ["projector"]);
    let (status, read) = call(address, "GET", "/v1/morphology/info/projector", None);
    assert_eq!((status, &read["class"]), (200, &json!("custom")), "{read}");
    let (status, usage) = call(address, "POST", "/v1/morphology/morphology_usage", Some(&json!({"morphology_name": "Projector"})));
    assert_eq!((status, usage), (200, json!([])));

    assert_eq!(map_with(address, &from, &to, &[]).0, 200);
    let rename = json!({"old_morphology_id": "projector", "new_morphology_id": "own"});
    let (status, renamed) = call(address, "PUT", "/v1/morphology/rename", Some(&rename));
    assert_eq!(status, 200, "{renamed}");
    // The name is free again, so it stands for the built in rule
    let (status, read) = call(address, "GET", "/v1/morphology/info/projector", None);
    assert_eq!((status, &read["class"]), (200, &json!("core")), "{read}");

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

fn create_custom(address: SocketAddr, name: &str, x: i32, sub_group: Option<&str>) -> String {
    let region = call(address, "GET", "/v1/region/regions_members", None).1.as_object().unwrap().iter().find(|(_, region)| !region["parent_region_id"].is_null()).map(|(id, _)| id.clone()).unwrap();
    let mut body = json!({"cortical_name": name, "cortical_dimensions": [2, 1, 1], "coordinates_3d": [x, 0, 0], "brain_region_id": region});
    if let Some(sub_group) = sub_group {
        body["sub_group_id"] = json!(sub_group);
    }
    let (status, made) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&body));
    assert_eq!(status, 200, "{made}");
    made["cortical_id"].as_str().unwrap().to_string()
}

fn properties(address: SocketAddr, id: &str) -> Value {
    let (status, body) = call(address, "POST", "/v1/cortical_area/cortical_area_properties", Some(&json!({"cortical_id": id})));
    assert_eq!(status, 200, "{body}");
    body
}

fn edit_area(address: SocketAddr, body: &Value) -> (u16, Value) {
    call(address, "PUT", "/v1/cortical_area/cortical_area", Some(body))
}

fn not_supported(names: &str) -> Value {
    let mut wanted = refusal(400, &format!("These settings can't be changed here, or don't exist: {names}"));
    wanted["error_data"] = json!({"FieldsNotSupported": names});
    wanted
}

/// What an area was read as, as a program sends it back to undo a deletion: every number of its own as a fraction, and not where the
/// area is
fn sent_back(read: &Value) -> Value {
    let mut body = read.clone();
    let fields = body.as_object_mut().unwrap();
    fields.remove("coordinates_3d");
    fields.remove("coordinates_2d");
    for value in fields.values_mut() {
        if let Some(number) = value.as_f64() {
            *value = json!(number);
        }
    }
    body
}

#[test]
fn the_old_names_of_settings_are_taken() {
    let (mut brain, address) = start_server();
    let area = create_custom(address, "Old names", 0, None);
    let spellings: [(&str, Value, &str, Value); 16] = [
        ("name", json!("Renamed"), "cortical_name", json!("Renamed")),
        ("position", json!({"x": 1, "y": 2, "z": 3}), "coordinates_3d", json!([1, 2, 3])),
        ("coordinates", json!([4, 5, 6]), "coordinates_3d", json!([4, 5, 6])),
        ("coordinate_2d", json!({"x": 7, "y": 8}), "coordinates_2d", json!([7, 8])),
        ("firing_threshold", json!(3.0), "neuron_fire_threshold", json!(3.0)),
        ("firing_threshold_limit", json!(9.0), "neuron_firing_threshold_limit", json!(9.0)),
        ("firing_threshold_increment", json!(0.5), "neuron_fire_threshold_increment", json!([0.5, 0.5, 0.5])),
        ("firing_threshold_increment_y", json!(1.0), "neuron_fire_threshold_increment", json!([0.5, 1.0, 0.5])),
        ("refrac", json!(2), "neuron_refractory_period", json!(2)),
        ("leak", json!(0.25), "neuron_leak_coefficient", json!(0.25)),
        ("snooze_length", json!(4), "neuron_snooze_period", json!(4)),
        ("consecutive_fire_cnt_max", json!(6), "neuron_consecutive_fire_count", json!(6)),
        ("excitability", json!(0.5), "neuron_excitability", json!(0.5)),
        ("postsynaptic_current", json!(2.0), "neuron_post_synaptic_potential", json!(2.0)),
        ("postsynaptic_current_max", json!(4.0), "neuron_post_synaptic_potential_max", json!(4.0)),
        ("mp_charge_accumulation", json!(true), "neuron_mp_charge_accumulation", json!(true)),
    ];
    for (key, value, read_as, expected) in spellings {
        let (status, body) = edit_area(address, &json!({"cortical_id": area, key: value, "requester_agent_id": "somebody"}));
        assert_eq!(status, 200, "{key}: {body}");
        assert_eq!(properties(address, &area)[read_as], expected, "{key}");
    }

    // One setting under two names, as before
    let before = properties(address, &area);
    assert_eq!(edit_area(address, &json!({"cortical_id": area, "name": "One", "cortical_name": "Other"})).0, 400);
    assert_eq!(properties(address, &area), before);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

// The number of the coding is read with the area to make it again, and an edit holds settings only
#[test]
fn the_coding_number_of_a_sensor_area_is_refused_in_an_edit_and_the_area_stays_as_it_was() {
    let (mut brain, address) = start_server();
    let unit = json!({
        "cortical_id": "isvi", "cortical_type": "IPU", "group_id": 0, "device_count": 1, "coordinates_3d": [0, 0, 0],
        "per_device_dimensions": [8, 8, 1], "data_type_configs_by_subunit": {"0": 265},
    });
    let (status, made) = call(address, "POST", "/v1/cortical_area/cortical_area", Some(&unit));
    assert_eq!(status, 200, "{made}");
    let area = made["cortical_id"].as_str().unwrap();
    let read = properties(address, area);
    assert_eq!(read["data_type_config"], 265, "{read}");

    for number in [&read["data_type_config"], &json!(9)] {
        let body = json!({"cortical_id": area, "cortical_name": "Renamed", "data_type_config": number});
        assert_eq!(edit_area(address, &body), (400, not_supported("data_type_config")), "{number}");
        assert_eq!(properties(address, area), read);
    }

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

#[test]
fn what_an_area_holds_already_is_taken_back_and_anything_else_that_cannot_be_set_is_refused_by_name() {
    let (mut brain, address) = start_server();
    let ordinary = create_custom(address, "Ordinary", 0, None);
    let target = create_custom(address, "Target", 9, None);
    let memory = create_custom(address, "Memory", 18, Some("MEMORY"));
    let rule = json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1});
    let mapping = json!({"src_cortical_area": ordinary, "dst_cortical_area": target, "mapping_string": [rule]});
    let (status, mapped) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&mapping));
    assert_eq!(status, 200, "{mapped}");

    for area in [&ordinary, &memory] {
        let read = properties(address, area);
        let (status, body) = edit_area(address, &sent_back(&read));
        assert_eq!(status, 200, "{body}");
        assert_eq!(properties(address, area), read);
    }

    let read = properties(address, &ordinary);
    for (key, other) in [
        ("cortical_type", json!("memory")),
        ("neuron_count", json!(999)),
        ("synapse_count", json!(999)),
        ("cortical_idx", json!(999)),
        ("properties", json!({"cortical_mapping_dst": {}})),
        ("associative_mappings", json!([1])),
    ] {
        assert_eq!(edit_area(address, &json!({"cortical_id": ordinary, key: other})), (400, not_supported(key)), "{key}");
        assert_eq!(edit_area(address, &json!({"cortical_id": ordinary, key: null})).0, 200, "{key}");
    }
    assert_eq!(properties(address, &ordinary), read);

    // A setting the area can take is sent on even if it repeats what the area has, next to one that is left out
    let body = json!({"cortical_id": ordinary, "neuron_fire_threshold": read["neuron_fire_threshold"], "cortical_name": "Renamed", "neuron_count": read["neuron_count"]});
    assert_eq!(edit_area(address, &body).0, 200);
    assert_eq!(properties(address, &ordinary)["cortical_name"], "Renamed");

    // A setting of memory areas on one that is none
    assert_eq!(edit_area(address, &json!({"cortical_id": ordinary, "temporal_depth": 3})), (400, not_supported("temporal_depth")));

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

#[test]
fn a_shared_setting_one_of_the_areas_holds_already_goes_to_those_that_can_take_it() {
    let (mut brain, address) = start_server();
    let ordinary = create_custom(address, "Ordinary", 0, None);
    let memory = create_custom(address, "Memory", 9, Some("MEMORY"));
    let held = properties(address, &memory)["neuron_leak_coefficient"].as_f64().unwrap();
    let other = if held == 0.5 { 0.25 } else { 0.5 };
    assert_eq!(edit_area(address, &json!({"cortical_id": ordinary, "neuron_leak_coefficient": other})).0, 200);

    let many = |body: Value| call(address, "PUT", "/v1/cortical_area/multi/cortical_area", Some(&body));
    let (status, body) = many(json!({"cortical_id_list": [ordinary, memory], "leak": held, ordinary.as_str(): {"name": "Own name"}}));
    assert_eq!(status, 200, "{body}");
    let edited = properties(address, &ordinary);
    assert_eq!((&edited["neuron_leak_coefficient"], &edited["cortical_name"]), (&json!(held), &json!("Own name")));

    // A value the memory area does not hold is refused, and nothing changes
    let (status, body) = many(json!({"cortical_id_list": [ordinary, memory], "neuron_leak_coefficient": other}));
    assert_eq!((status, body), (400, not_supported("neuron_leak_coefficient")));
    assert_eq!(properties(address, &ordinary), edited);

    // An area that does not exist is what is said, also with a value the others hold
    let region = edited["parent_region_id"].clone();
    let (status, body) = many(json!({"cortical_id_list": [ordinary, memory, "AQDIAAMEBcg="], "parent_region_id": region}));
    assert_eq!((status, body), (400, refusal(400, "The cortical area does not exist")));
    assert_eq!(properties(address, &ordinary), edited);

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// A key added to one of the two lists, and forgotten where the genome tells whether it is given, would be ignored without a word
#[test]
fn each_setting_of_one_kind_of_area_is_refused_by_name_on_the_other() {
    let (mut brain, address) = start_server();
    let ordinary = create_custom(address, "Ordinary", 0, None);
    let memory = create_custom(address, "Memory", 9, Some("MEMORY"));
    for (keys, area) in [(&MEMORY_AREA_KEYS[..], &ordinary), (&KEYS_NOT_OF_MEMORY_AREAS[..], &memory)] {
        let read = properties(address, area);
        for &key in keys {
            // None of these is what the area holds
            let value = match key {
                "neuron_init_lifespan" | "neuron_lifespan_growth_rate" | "neuron_longterm_mem_threshold" | "temporal_depth" | "memory_neuron_cap" => json!(7),
                "ltm_eviction" => json!("lru"),
                "neuron_fire_threshold_increment" => json!([0.625, 0.625, 0.625]),
                "neuron_leak_homeostat" => json!({"gain": 0.625}),
                "neuron_mp_charge_accumulation" => json!(read[key] != json!(true)),
                "firing_threshold_increment_x" | "firing_threshold_increment_y" | "firing_threshold_increment_z" | "neuron_constant_leak"
                | "neuron_leak_coefficient" | "neuron_leak_variability" | "neuron_excitability" | "neuron_post_synaptic_potential_max"
                | "neuron_degeneracy_coefficient" => json!(0.625),
                _ => panic!("no value to send for {key}"),
            };
            assert_eq!(edit_area(address, &json!({"cortical_id": area, key: value})), (400, not_supported(key)), "{key}");
        }
        assert_eq!(properties(address, area), read);
    }
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

fn edit_areas(address: SocketAddr, body: &Value) -> (u16, Value) {
    call(address, "PUT", "/v1/cortical_area/multi/cortical_area", Some(body))
}

/// The leak that adjusts itself, in its old block and in the genome's words
fn leaks(address: SocketAddr, id: &str) -> (Value, Value) {
    let read = properties(address, id);
    // The Brain Visualizer takes what is at the top level over what is in `properties`
    assert_eq!(read.get("rate_modulated_leak"), None);
    (read["properties"]["rate_modulated_leak"].clone(), read["neuron_leak_homeostat"].clone())
}

#[test]
fn the_old_block_of_the_leak_that_adjusts_itself_is_taken_and_read_back() {
    let (mut brain, address) = start_server();
    let area = create_custom(address, "Leaking", 0, None);
    let memory = create_custom(address, "Memory", 9, Some("MEMORY"));
    let edit = |block: Value| edit_area(address, &json!({"cortical_id": area, "rate_modulated_leak": block}));
    assert_eq!(leaks(address, &area), (json!(null), json!(null)));

    // What is not given gets the old default
    assert_eq!(edit(json!({"enabled": true, "gain": 0.25})).0, 200);
    let (block, homeostat) = leaks(address, &area);
    assert_eq!((&block["enabled"], &block["gain"], &block["update_rule"], &block["leak_target"]), (&json!(true), &json!(0.25), &json!("proportional"), &json!("coefficient")));
    assert_eq!((&block["target_mode"], &block["silent_neurons"], &block["arm_bursts"]), (&json!("area"), &json!("one_sided"), &json!(500)));
    assert!(block["leak_min"].is_number() && block.get("leak_current_min").is_none(), "{block}");
    assert_eq!((&homeostat["gain"], &homeostat["rule"], &homeostat["target"]), (&json!(0.25), &json!("Proportional"), &json!("Coefficient")));

    // Also in the reads of several areas
    let list = json!({"cortical_id_list": [area]});
    let (_, several) = call(address, "POST", "/v1/cortical_area/multi/cortical_area_properties", Some(&list));
    let (_, all) = call(address, "GET", "/v1/connectome/cortical_areas/list/detailed", None);
    for read in [several, all] {
        assert_eq!(read[area.as_str()]["properties"]["rate_modulated_leak"], block);
    }

    // The block as it was read changes nothing, alone or with all else that was read
    assert_eq!(edit(block.clone()).0, 200);
    assert_eq!(leaks(address, &area), (block.clone(), homeostat.clone()));
    let read = properties(address, &area);
    let (status, body) = edit_area(address, &sent_back(&read));
    assert_eq!(status, 200, "{body}");
    assert_eq!(properties(address, &area), read);

    // Only what is given changes, and null is the default
    assert_eq!(edit(json!({"gain": 0.5, "arm_bursts": 20})).0, 200);
    let changed = leaks(address, &area).0;
    assert_eq!((&changed["gain"], &changed["arm_bursts"], &changed["leak_max"]), (&json!(0.5), &json!(20), &block["leak_max"]));
    assert_eq!(edit(json!({"arm_bursts": null})).0, 200);
    let current = json!({"leak_target": "current", "leak_current_min": 1.0, "leak_current_max": 3.0});
    assert_eq!(edit(current).0, 200);
    let changed = leaks(address, &area).0;
    assert_eq!((&changed["arm_bursts"], &changed["leak_current_max"], changed.get("leak_max")), (&json!(500), &json!(3.0), None));

    for (block, names) in [
        (json!({"update_rule": "other"}), None),
        (json!({"leak_target": "coefficient", "leak_min": 0.5, "leak_max": 0.25}), None),
        // More bursts and levels than the model can count
        (json!({"arm_bursts": 16777217}), None),
        (json!({"leak_levels": 16777217}), None),
        (json!({"arm_epoch": 2}), Some("rate_modulated_leak.arm_epoch")),
        (json!({"arm_epoch": 2, "update_rule": "other"}), Some("rate_modulated_leak.arm_epoch")),
    ] {
        let (status, body) = edit(block.clone());
        assert_eq!(status, 400, "{block}");
        match names {
            Some(names) => assert_eq!(body, not_supported(names), "{block}"),
            None => assert!(!body.to_string().contains("rate_modulated_leak"), "{block}: {body}"),
        }
        assert_eq!(leaks(address, &area).0, changed, "{block}");
    }
    // Both names for the one leak
    let both = json!({"cortical_id": area, "rate_modulated_leak": {"gain": 0.25}, "neuron_leak_homeostat": {"gain": 0.75}});
    assert_eq!(edit_area(address, &both), (400, not_supported("rate_modulated_leak")));
    let on_memory = json!({"cortical_id": memory, "rate_modulated_leak": {"enabled": true}});
    assert_eq!(edit_area(address, &on_memory), (400, not_supported("rate_modulated_leak")));
    let nowhere = json!({"cortical_id": "AQDIAAMEBcg=", "rate_modulated_leak": {"enabled": true}});
    assert_eq!(edit_area(address, &nowhere), (400, refusal(400, "The cortical area does not exist")));

    for off in [json!({"enabled": false}), json!(null)] {
        assert_eq!(edit(json!({"enabled": true})).0, 200);
        assert!(leaks(address, &area).0.is_object());
        assert_eq!(edit(off.clone()).0, 200, "{off}");
        assert_eq!(leaks(address, &area), (json!(null), json!(null)), "{off}");
    }
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

#[test]
fn a_shared_old_leak_block_comes_before_the_one_of_an_area() {
    let (mut brain, address) = start_server();
    let [one, two] = ["One", "Two"].map(|name| create_custom(address, name, if name == "One" { 0 } else { 9 }, None));
    assert_eq!(edit_area(address, &json!({"cortical_id": two, "rate_modulated_leak": {"enabled": true, "arm_bursts": 7}})).0, 200);

    // Each area keeps what it had, then gets the shared block, then its own
    let body = json!({"cortical_id_list": [one, two], "rate_modulated_leak": {"enabled": true, "gain": 0.75}, one.as_str(): {"rate_modulated_leak": {"target_firing_per_burst": 0.5}}});
    let (status, answer) = edit_areas(address, &body);
    assert_eq!(status, 200, "{answer}");
    let (of_one, of_two) = (leaks(address, &one).0, leaks(address, &two).0);
    assert_eq!((&of_one["gain"], &of_one["target_firing_per_burst"], &of_one["arm_bursts"]), (&json!(0.75), &json!(0.5), &json!(500)));
    assert_eq!((&of_two["gain"], &of_two["arm_bursts"]), (&json!(0.75), &json!(7)));

    // A fault in the block of one area leaves both as they are, also next to a name that can't be set
    for own in [json!({"update_rule": "other"}), json!({"zebra": 1})] {
        let body = json!({"cortical_id_list": [one, two], "rate_modulated_leak": {"gain": 0.25}, two.as_str(): {"rate_modulated_leak": own}});
        assert_eq!(edit_areas(address, &body).0, 400, "{own}");
        assert_eq!((&leaks(address, &one).0, &leaks(address, &two).0), (&of_one, &of_two), "{own}");
    }

    // Switched off for both. A gain alone doesn't switch it on again
    let body = json!({"cortical_id_list": [one, two], "rate_modulated_leak": null, one.as_str(): {"rate_modulated_leak": {"gain": 0.25}}});
    let (status, answer) = edit_areas(address, &body);
    assert_eq!(status, 200, "{answer}");
    assert_eq!((leaks(address, &one).0, leaks(address, &two).0), (json!(null), json!(null)));

    // The genome's own words: the shared settings are complete, and those of one area are not
    let shared = json!({
        "rule": "Proportional", "target": "Coefficient", "set_point": "Area", "silent_neurons": "OneSided", "target_firing_per_burst": 0.125,
        "rate_ema_tau_bursts": 50.0, "gain": 0.25, "min": 0.0625, "max": 0.5, "update_every_n_bursts": 1, "arm_bursts": 500,
        "min_target_firing_per_burst": 0.0078125, "leak_levels": 2, "counter_timeout_bursts": 1,
    });
    let body = json!({"cortical_id_list": [one, two], "neuron_leak_homeostat": shared, two.as_str(): {"neuron_leak_homeostat": {"gain": 0.5}}});
    let (status, answer) = edit_areas(address, &body);
    assert_eq!(status, 200, "{answer}");
    assert_eq!((&leaks(address, &one).1["gain"], &leaks(address, &two).1["gain"]), (&json!(0.25), &json!(0.5)));

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

#[test]
fn the_list_of_settings_gives_the_old_names_over_http() {
    let (mut brain, address) = start_server();
    let (status, body) = call(address, "GET", "/v1/cortical_area/parameter_schema", None);
    assert_eq!(status, 200, "{body}");
    let listed: Vec<(&str, &Value)> = body["parameters"]
        .as_array()
        .expect("the parameters")
        .iter()
        .filter(|parameter| parameter["aliases"] != json!([]))
        .map(|parameter| (parameter["key"].as_str().unwrap(), &parameter["aliases"]))
        .collect();
    assert_eq!(
        listed,
        [("coordinates_2d", &json!(["coordinate_2d"])), ("cortical_dimensions", &json!(["dimensions"])), ("neurons_per_voxel", &json!(["cortical_neuron_per_vox_count"]))]
    );

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

