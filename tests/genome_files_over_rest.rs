//! Saving and downloading the genome of a running brain over HTTP. The tests of the reference genomes need a folder
//! outside the repository: `FEAGI_REFERENCE_SET` names it, with `genomes/`. `FEAGI_LARGE_GENOME` names one large genome
#![cfg(all(feature = "runtime_feagi_design_server", feature = "legacy-genomes"))]

#[path = "common/ports.rs"]
mod ports;

use core::time::Duration;
use feagi::connectome::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi::feagi_basis::parallelism::block_on_thread;
use feagi::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi::feagi_basis::target_frequency::TargetFrequency;
use feagi::genome::data::genomes::file::{GENOME_FILE_HEADER_LENGTH, GENOME_FILE_MARKER};
use feagi::genome::data::genomes::genome_builder::GenomeBuilder;
use feagi::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi::genome::genome_worker::genome_load::BuiltInGenomes;
use feagi::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi::migrator::migrate_genome;
use feagi::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use ports::free_address;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;
type Genome = GenomeStorageLiteOrFull<FIQ>;

/// Sends one request, and gives the status, the head and the body of the reply
fn raw(address: SocketAddr, method: &str, path: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let end = response.windows(4).position(|window| window == b"\r\n\r\n").expect("a reply has a head");
    let head = String::from_utf8_lossy(&response[..end]).into_owned();
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("a reply has a status line");
    (status, head, response[end + 4..].to_vec())
}

/// The status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let body = body.map(Value::to_string).unwrap_or_default();
    let (status, _, reply) = raw(address, method, path, body.as_bytes());
    let text = String::from_utf8_lossy(&reply).trim().to_string();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn ok(address: SocketAddr, method: &str, path: &str, body: Option<Value>) -> Value {
    let (status, reply) = call(address, method, path, body.as_ref());
    assert_eq!(status, 200, "{method} {path} {body:?} {reply}");
    reply
}

fn burst_count(address: SocketAddr) -> u64 {
    ok(address, "GET", "/v1/burst_engine/burst_counter", None).as_u64().unwrap()
}

struct Brain {
    worker: DesignerBrainServerWorker,
    address: SocketAddr,
}

impl Brain {
    /// Starts a brain server with the genome, and waits until the brain answers with its areas
    fn start(genome: Genome, data_folder: Option<PathBuf>) -> Self {
        let areas = match &genome {
            GenomeStorageLiteOrFull::Lite(genome) => genome.get_cortical_areas().len(),
            GenomeStorageLiteOrFull::Full(genome) => genome.get_cortical_areas().len(),
        };
        let address = free_address();
        let mut zenoh = ZenohConfigurationBuilder::new();
        zenoh.set_ws_server_bind(free_address());
        let builder = DesignerBrainServerWorkerBuilder {
            advertised_addresses: Default::default(),
            rest_server_socket: address,
            rest_web_page_access: WebPageAccess::default(),
            auto_create_missing_cortical_areas: true,
            zenoh_configuration: zenoh.build().unwrap(),
            initial_genome: genome,
            run_seed: 0,
            data_folder, built_in_genomes: BuiltInGenomes {
                barebones: None,
                essential: Some(essentials().to_file_bytes().unwrap().leak()),
            },
        };
        let worker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
        let start = Instant::now();
        loop {
            let (status, listed) = call(address, "GET", "/v1/cortical_area/cortical_area/geometry", None);
            let (_, engine) = call(address, "GET", "/v1/burst_engine/status", None);
            if status == 200 && listed.as_object().is_some_and(|listed| listed.len() == areas) && engine["active"] == json!(true) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(120), "the brain never came up: {listed} {engine}");
            std::thread::sleep(Duration::from_millis(10));
        }
        Brain { worker, address }
    }

    fn download(&self) -> Vec<u8> {
        let (status, head, body) = raw(self.address, "GET", "/v1/genome/download", &[]);
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        assert!(head.to_ascii_lowercase().contains("content-type: application/vnd.feagi.genome"), "{head}");
        body
    }

    fn stop(mut self) {
        block_on_thread(self.worker.stop()).expect("the brain server stops");
        self.worker.join().expect("the brain server did not panic");
    }
}

fn read_genome(bytes: &[u8]) -> Genome {
    Genome::from_file_bytes(bytes).unwrap_or_else(|error| panic!("the downloaded genome doesn't load: {error}"))
}

fn essentials() -> Genome {
    GenomeStorageLiteOrFull::Lite(
        GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap()).export_as_storage_genome_lite(),
    )
}

fn converted(path: &Path) -> Genome {
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    migrate_genome(&bytes)
        .unwrap_or_else(|error| panic!("{}: cannot convert: {error}", path.display()))
        .genome
}

/// Lists of names come from maps, so their order says nothing
fn ordered(value: &mut Value) {
    match value {
        Value::Array(items) => {
            items.iter_mut().for_each(ordered);
            items.sort_by_cached_key(Value::to_string);
        }
        Value::Object(entries) => entries.values_mut().for_each(ordered),
        _ => {}
    }
}

/// An area's place in the engine is not part of the genome
fn without_places(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(without_places),
        Value::Object(entries) => {
            entries.remove("cortical_idx");
            entries.values_mut().for_each(without_places);
        }
        _ => {}
    }
}

/// What the server reports about the genome that runs. Learning freezes are left out, as a genome file holds none
fn reported(address: SocketAddr) -> Vec<(String, Value)> {
    let mut report = Vec::new();
    for path in [
        "/v1/cortical_area/cortical_area/geometry",
        "/v1/cortical_area/cortical_map_detailed",
        "/v1/region/regions_members",
        "/v1/morphology/morphologies",
        "/v1/modulator/modulators",
        "/v1/genome/name",
    ] {
        report.push((path.to_string(), ok(address, "GET", path, None)));
    }
    let areas: Vec<String> = report[0].1.as_object().unwrap().keys().cloned().collect();
    for area in areas {
        let properties = ok(
            address,
            "POST",
            "/v1/cortical_area/cortical_area_properties",
            Some(json!({"cortical_id": area})),
        );
        report.push((format!("properties of {area}"), properties));
    }
    let health = ok(address, "GET", "/v1/system/health_check", None);
    report.push((
        "counts".into(),
        json!([
            health["cortical_area_count"],
            health["neuron_count"],
            health["synapse_count"],
            health["simulation_timestep"]
        ]),
    ));
    report.iter_mut().for_each(|(_, value)| {
        without_places(value);
        ordered(value);
    });
    report
}

/// Makes one edit of every kind, and gives how many were made
fn edit_everything(address: SocketAddr) -> usize {
    let mut edits = 0;
    let mut edit = |method: &str, path: &str, body: Value| {
        edits += 1;
        ok(address, method, path, Some(body))
    };
    let text = |value: &Value| value.as_str().unwrap().to_string();
    let regions = ok(address, "GET", "/v1/region/regions_members", None);
    let root = regions
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, region)| region["parent_region_id"].is_null())
        .unwrap()
        .0
        .clone();

    let outer = text(
        &edit(
            "POST",
            "/v1/region/region",
            json!({"title": "Outer", "parent_region_id": root, "coordinate_2d": [1, 2], "coordinate_3d": [3, 4, 5]}),
        )["region_id"],
    );
    let inner = text(
        &edit(
            "POST",
            "/v1/region/region",
            json!({"title": "Inner", "parent_region_id": outer, "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]}),
        )["region_id"],
    );
    let area = |name: &str, size: [u32; 3], kind: Option<&str>| {
        let mut body = json!({"cortical_name": name, "cortical_dimensions": size, "coordinates_3d": [20, 0, 0], "brain_region_id": outer});
        if let Some(kind) = kind {
            body["sub_group_id"] = json!(kind);
        }
        body
    };
    let from = text(&edit("POST", "/v1/cortical_area/custom_cortical_area", area("From", [2, 2, 1], None))["cortical_id"]);
    let to = text(&edit("POST", "/v1/cortical_area/custom_cortical_area", area("To", [3, 1, 1], None))["cortical_id"]);
    let doomed = text(&edit("POST", "/v1/cortical_area/custom_cortical_area", area("Doomed", [2, 2, 2], None))["cortical_id"]);
    let memory = text(
        &edit(
            "POST",
            "/v1/cortical_area/custom_cortical_area",
            area("Memory", [1, 1, 1], Some("MEMORY")),
        )["cortical_id"],
    );

    edit(
        "PUT",
        "/v1/cortical_area/cortical_area",
        json!({"cortical_id": from, "coordinates_3d": {"x": 5, "y": 6, "z": 7}}),
    );
    edit(
        "PUT",
        "/v1/cortical_area/cortical_area",
        json!({"cortical_id": to, "neuron_constant_leak": 0.5, "rate_modulated_leak": {"enabled": true, "gain": 0.3}}),
    );
    edit(
        "PUT",
        "/v1/cortical_area/cortical_area",
        json!({"cortical_id": from, "cortical_dimensions": {"x": 4, "y": 4, "z": 2}}),
    );
    edit(
        "PUT",
        "/v1/cortical_area/cortical_area",
        json!({"cortical_id": to, "cortical_name": "Renamed", "neuron_fire_threshold": 2.5, "neuron_leak_coefficient": 0.25, "neuron_refractory_period": 3}),
    );
    edit(
        "POST",
        "/v1/morphology/morphology",
        json!({"morphology_name": "made_here", "morphology_type": "vectors", "morphology_parameters": {"vectors": [[0, 0, 0]]}}),
    );
    let rule = json!({"morphology_id": "made_here", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 4.0, "plasticity_flag": true, "plasticity_constant": 1.0,
        "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1});
    let mapping = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": [rule]});
    edit("PUT", "/v1/cortical_mapping/mapping_properties", mapping.clone());
    let settings = json!({"type": "synaptic.gate", "magnitude_percent": 50.0, "effect_duration_bursts": 3, "rest_bursts": 0, "graded": false});
    edit("POST", "/v1/modulator/modulator?modulator_id=Gate", settings.clone());
    let mut slower = settings;
    slower["effect_duration_bursts"] = json!(7);
    edit("PUT", "/v1/modulator/modulator?modulator_id=Gate", slower);
    let threshold =
        json!({"type": "neuro.firing_threshold", "magnitude_percent": 20.0, "effect_duration_bursts": 3, "rest_bursts": 0, "graded": false});
    edit("POST", "/v1/modulator/modulator?modulator_id=Alert", threshold);
    edit(
        "PUT",
        "/v1/cortical_area/cortical_area",
        json!({"cortical_id": to, "modulators": ["Alert"]}),
    );
    let mut gated = mapping;
    gated["mapping_string"][0]["modulators"] = json!(["Gate"]);
    edit("PUT", "/v1/cortical_mapping/mapping_properties", gated);
    edit(
        "POST",
        "/v1/cortical_area/clone",
        json!({"source_area_id": from, "new_name": "Copy", "coordinates_3d": [30, 5, 5], "coordinates_2d": [1, 1], "parent_region_id": outer, "clone_cortical_mapping": true}),
    );
    let input = json!({"src_cortical_area": from, "dst_cortical_area": memory, "mapping_string": [{"morphology_id": "episodic_memory", "morphology_scalar": [1, 1, 1],
        "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "synaptic_delay_bursts": 1}]});
    edit("PUT", "/v1/cortical_mapping/mapping_properties", input);
    let learned = json!({"src_cortical_area": memory, "dst_cortical_area": to, "mapping_string": [{"morphology_id": "associative_memory", "morphology_scalar": [1, 1, 1],
        "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": true, "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0, "plasticity_window": 3, "synaptic_delay_bursts": 1}]});
    edit("PUT", "/v1/cortical_mapping/mapping_properties", learned);
    edit(
        "PUT",
        "/v1/cortical_mapping/plasticity_frozen",
        json!({"src_cortical_area": from, "dst_cortical_area": to, "frozen": true}),
    );
    edit(
        "PUT",
        "/v1/cortical_area/learning_frozen",
        json!({"cortical_area": memory, "frozen": true}),
    );
    edit(
        "PUT",
        "/v1/cortical_area/cortical_area",
        json!({"cortical_id": from, "visible": false, "cortical_sub_group": "eyes"}),
    );
    edit("DELETE", "/v1/cortical_area/cortical_area", json!({"cortical_id": doomed}));
    let templates = ok(address, "GET", "/v1/genome/cortical_template", None);
    let config = &templates["omot"]["subunits"]["0"]["supported_data_types"][0]["config_value"];
    let unit = json!({"cortical_id": "omot", "cortical_type": "OPU", "device_count": 3, "coordinates_3d": [0, 30, 0], "coordinates_2d": [null, null],
        "data_type_configs_by_subunit": {"0": config}, "per_device_dimensions_by_subunit": {"0": [1, 1, 11]}, "neurons_per_voxel": 1, "unit_id": 0, "group_id": 0});
    edit("POST", "/v1/cortical_area/cortical_area", unit);
    let listed = ok(address, "GET", "/v1/cortical_area/cortical_area/geometry", None);
    let motor = listed
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, area)| area["cortical_type"] == json!("motor") || area["cortical_type"] == json!("opu"))
        .map(|(id, _)| id.clone());
    let motor = motor.unwrap_or_else(|| panic!("no motor area: {listed}"));
    edit("PUT", "/v1/cortical_area/cortical_area", json!({"cortical_id": motor, "dev_count": 5}));
    edit(
        "POST",
        "/v1/cortical_area/move_groups",
        json!({"requester_agent_id": "a program", "moves": [{"cortical_id": motor, "group_id": 7}]}),
    );
    edit(
        "PUT",
        "/v1/region/region",
        json!({"region_id": inner, "title": "Nested", "description": "Words", "coordinates_3d": [7, 8, 9]}),
    );
    edit(
        "PUT",
        "/v1/region/relocate_members",
        json!({&inner: {"parent_region_id": root, "coordinate_2d": [10, 11]}}),
    );
    edit("POST", "/v1/burst_engine/simulation_timestep", json!({"simulation_timestep": 0.008}));
    edits
}

/// Two categories have `genome/download`: genome files, whose reply is the file, and the genome category, which declares
/// a JSON value and does not answer it yet. The order of the REST group picks genome files, and this fails if it is changed
#[test]
fn a_download_gives_the_binary_file() {
    let brain = Brain::start(essentials(), None);
    // Checks the content type too
    let bytes = brain.download();
    brain.stop();
    assert!(serde_json::from_slice::<Value>(&bytes).is_err(), "the download is JSON");
    read_genome(&bytes);
}

/// Opening a pipe or a device can wait forever, so neither is opened
#[cfg(unix)]
#[test]
fn saving_refuses_at_once_what_is_not_a_normal_file() {
    let folder = std::env::temp_dir().join(format!("feagi-not-a-file-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let pipe = folder.join("pipe.genome");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    let device = folder.join("device.genome");
    std::os::unix::fs::symlink("/dev/null", &device).unwrap();
    let notes = folder.join("notes.genome");
    std::fs::write(&notes, "my notes").unwrap();
    let notes_link = folder.join("notes-link.genome");
    std::os::unix::fs::symlink(&notes, &notes_link).unwrap();
    let real = folder.join("real.genome");
    let real_link = folder.join("real-link.genome");

    let brain = Brain::start(essentials(), None);
    let address = brain.address;
    let save = move |target: PathBuf| {
        let (reply, replied) = std::sync::mpsc::channel();
        std::thread::spawn(move || reply.send(call(address, "POST", "/v1/genome/save", Some(&json!({ "file_path": target.to_str().unwrap() })))));
        replied.recv_timeout(Duration::from_secs(10)).expect("the save did not answer")
    };
    for target in [&pipe, &device, &notes, &notes_link] {
        let (status, reply) = save(target.clone());
        assert_eq!((status, &reply["error"]), (400, &json!("WouldOverwriteAnotherFile")), "{} {reply}", target.display());
    }
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "my notes");

    // The file worker goes on, and a link to a genome file is saved through
    assert_eq!(save(real.clone()).0, 200);
    std::os::unix::fs::symlink(&real, &real_link).unwrap();
    assert_eq!(save(real_link).0, 200);
    brain.stop();
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_downloaded_genome_holds_every_edit() {
    let brain = Brain::start(essentials(), None);
    let edits = edit_everything(brain.address);
    assert!(edits >= 20, "{edits}");
    let before = reported(brain.address);
    let bytes = brain.download();
    brain.stop();

    let brain = Brain::start(read_genome(&bytes), None);
    let after = reported(brain.address);
    let again = brain.download();
    brain.stop();
    let mut different = Vec::new();
    for (name, value) in &before {
        let other = after.iter().find(|(other, _)| other == name).map(|(_, value)| value);
        if other != Some(value) {
            different.push(format!("{name}:\n  before {value}\n  after  {}", other.unwrap_or(&Value::Null)));
        }
    }
    println!(
        "{edits} edits, {} reports, {} bytes, downloaded again the same: {}",
        before.len(),
        bytes.len(),
        bytes == again
    );
    assert!(different.is_empty() && before.len() == after.len(), "{}", different.join("\n"));
    assert_eq!(bytes, again);
}

const DOWNLOAD_REGION: &str = "/v1/genome/download_region";
/// A region ID that no brain holds
const UNKNOWN_REGION: &str = "01890000-0000-7000-8000-000000000000";

fn region_file(address: SocketAddr, region: &str) -> Vec<u8> {
    let (status, head, body) = raw(address, "GET", &format!("{DOWNLOAD_REGION}?region_id={region}"), &[]);
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let head = head.to_ascii_lowercase();
    assert!(head.contains("content-type: application/vnd.feagi.genome"), "{head}");
    assert!(
        head.contains("content-disposition: attachment; filename=\"feagi_region.genome\""),
        "{head}"
    );
    body
}

fn root_region(address: SocketAddr) -> String {
    let regions = ok(address, "GET", "/v1/region/regions_members", None);
    let mut all = regions.as_object().unwrap().iter();
    all.find(|(_, region)| region["parent_region_id"].is_null()).unwrap().0.clone()
}

/// The areas, the mappings and the properties of the given areas, and the region without its parent
fn region_report(address: SocketAddr, region: &str, areas: &[&str]) -> Vec<Value> {
    let mut members = ok(address, "GET", "/v1/region/regions_members", None)[region].clone();
    members.as_object_mut().unwrap().remove("parent_region_id");
    let map = ok(address, "GET", "/v1/cortical_area/cortical_map_detailed", None);
    let mut report = vec![members];
    for area in areas {
        report.push(map[area].clone());
        report.push(ok(
            address,
            "POST",
            "/v1/cortical_area/cortical_area_properties",
            Some(json!({"cortical_id": area})),
        ));
    }
    report.iter_mut().for_each(|value| {
        without_places(value);
        ordered(value);
    });
    report
}

#[test]
fn a_downloaded_region_starts_a_brain_of_its_own() {
    let brain = Brain::start(essentials(), None);
    let address = brain.address;
    let root = root_region(address);
    let make_region = |title: &str| {
        let body = json!({"title": title, "parent_region_id": root, "coordinate_2d": [1, 2], "coordinate_3d": [3, 4, 5]});
        ok(address, "POST", "/v1/region/region", Some(body))["region_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (region, elsewhere) = (make_region("Kept"), make_region("Elsewhere"));
    let area = |name: &str, parent: &str, place: i32| {
        let body = json!({"cortical_name": name, "cortical_dimensions": [2, 2, 1], "coordinates_3d": [place, 0, 0], "brain_region_id": parent});
        let made = ok(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(body));
        made["cortical_id"].as_str().unwrap().to_string()
    };
    let port = area("Port", &region, 20);
    let inside = area("Inside", &region, 30);
    let outside = area("Outside", &elsewhere, 40);
    let encoding = json!({&port: {"kind": "Boolean", "signed": false}});
    ok(
        address,
        "PUT",
        "/v1/region/region",
        Some(json!({"region_id": region, "designated_inputs": [port], "port_encoding": encoding})),
    );
    ok(
        address,
        "PUT",
        "/v1/region/region",
        Some(json!({"region_id": elsewhere, "designated_outputs": [outside]})),
    );
    let map = |from: &str, to: &str| {
        let rule = json!({"morphology_id": "projector", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0,
            "plasticity_flag": false, "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0});
        let body = json!({"src_cortical_area": from, "dst_cortical_area": to, "mapping_string": [rule]});
        ok(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(body));
    };
    ok(
        address,
        "PUT",
        "/v1/cortical_area/cortical_area",
        Some(json!({"cortical_id": inside, "visible": false, "cortical_sub_group": "eyes"})),
    );
    map(&port, &inside);
    map(&outside, &port);
    let kept = [port.as_str(), inside.as_str()];
    let mut before = region_report(address, &region, &kept);
    assert_eq!(before[0]["inputs"], json!([port]), "{}", before[0]);
    assert_eq!(before[0]["port_encoding"][&port]["kind"], json!("Boolean"), "{}", before[0]);

    assert_eq!(before[3], Value::Null);
    assert_eq!(
        (&before[4]["visible"], &before[4]["cortical_sub_group"]),
        (&json!(false), &json!("eyes")),
        "{}",
        before[4]
    );

    // The whole brain under the ID of its root
    assert_eq!(region_file(address, &root), brain.download());
    let bytes = region_file(address, &region);

    for (query, error) in [
        (String::new(), "RegionIdMissing"),
        ("?region_id=".into(), "RegionIdMissing"),
        ("?region_id=kept".into(), "UnknownRegion"),
        (format!("?region_id={UNKNOWN_REGION}"), "UnknownRegion"),
    ] {
        let (status, reply) = call(address, "GET", &format!("{DOWNLOAD_REGION}{query}"), None);
        assert_eq!((status, &reply["error"]), (400, &json!(error)), "{query} {reply}");
    }
    let bursts = burst_count(address);
    std::thread::sleep(Duration::from_millis(200));
    assert!(burst_count(address) > bursts);
    brain.stop();

    // Without the outside nothing crosses the edge into the port, and it takes in no synapses. The port list stays
    assert_eq!(before[2]["incoming_synapse_count"], json!(4), "{}", before[2]);
    before[0]["inputs"] = json!([]);
    before[2]["incoming_synapse_count"] = json!(0);
    let brain = Brain::start(read_genome(&bytes), None);
    assert_eq!(region_report(brain.address, &region, &kept), before);
    let regions = ok(brain.address, "GET", "/v1/region/regions_members", None);
    assert_eq!(regions.as_object().unwrap().len(), 2, "{regions}");
    let areas = ok(brain.address, "GET", "/v1/cortical_area/cortical_area/geometry", None);
    let areas: Vec<&String> = areas.as_object().unwrap().keys().collect();
    assert!(areas.len() == 2 && !areas.contains(&&outside), "{areas:?}");
    brain.stop();
}

#[test]
fn saving_writes_a_genome_file_and_leaves_other_files_alone() {
    let folder = std::env::temp_dir().join(format!("feagi-genome-files-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let data = folder.join("data");
    let brain = Brain::start(essentials(), Some(data.clone()));
    let address = brain.address;
    let save = |body: Value| call(address, "POST", "/v1/genome/save", Some(&body));
    assert_eq!(ok(address, "GET", "/v1/genome/file_name", None)["genome_file_name"], json!(""));

    // Without a path, into the data folder
    let (status, saved) = call(address, "POST", "/v1/genome/save", None);
    assert_eq!(status, 200, "{saved}");
    let path = PathBuf::from(saved["file_path"].as_str().unwrap());
    assert!(
        path.starts_with(data.join("cache").join(".genome")) && path.extension().is_some_and(|extension| extension == "genome"),
        "{saved}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), brain.download());
    assert_eq!(
        ok(address, "GET", "/v1/genome/file_name", None)["genome_file_name"],
        json!(path.file_name().unwrap().to_str().unwrap())
    );

    // With a path and a title, twice: a genome file is written over
    let named = folder.join("mine.genome");
    for title in ["First", "Second"] {
        let (status, saved) = save(json!({"file_path": named, "genome_title": title}));
        assert_eq!((status, &saved["message"]), (200, &json!("Genome saved")), "{saved}");
    }
    let genome = read_genome(&std::fs::read(&named).unwrap());
    let other = Brain::start(genome, None);
    assert_eq!(ok(other.address, "GET", "/v1/genome/name", None)["name"], json!("Second"));
    other.stop();

    // Refused, and nothing is changed
    let text = folder.join("notes.genome");
    std::fs::write(&text, b"not a genome").unwrap();
    let old = folder.join("old.genome");
    std::fs::write(&old, br#"{"genome_id": "old", "blueprint": {}}"#).unwrap();
    let locked = folder.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    set_read_only(&locked, true);
    for (body, status, error) in [
        (json!({"file_path": text}), 400, "WouldOverwriteAnotherFile"),
        (json!({"file_path": old}), 400, "WouldOverwriteAnotherFile"),
        (json!({"file_path": folder.join("mine.json")}), 400, "FileNameNotAllowed"),
        (json!({"file_path": locked.join("mine.genome")}), 500, "CannotWriteFile"),
        (
            json!({"file_path": folder.join("id.genome"), "genome_id": "x"}),
            400,
            "GenomeIdNotSupported",
        ),
        (
            json!({"file_path": folder.join("id.genome"), "genome_id": 7}),
            400,
            "GenomeIdNotSupported",
        ),
    ] {
        let (got, reply) = save(body.clone());
        assert_eq!((got, &reply["error"]), (status, &json!(error)), "{body} {reply}");
        println!("{got} {reply}");
    }
    set_read_only(&locked, false);
    assert_eq!(std::fs::read(&text).unwrap(), b"not a genome");
    assert_eq!(std::fs::read(&old).unwrap(), br#"{"genome_id": "old", "blueprint": {}}"#);
    assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 0);
    let mut left: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["data", "locked", "mine.genome", "notes.genome", "old.genome"]);
    brain.stop();

    let brain = Brain::start(essentials(), None);
    let (status, reply) = call(brain.address, "POST", "/v1/genome/save", None);
    assert_eq!((status, &reply["error"]), (400, &json!("NoDataFolder")), "{reply}");
    brain.stop();
    std::fs::remove_dir_all(&folder).unwrap();
}

fn set_read_only(folder: &Path, read_only: bool) {
    let mut permissions = std::fs::metadata(folder).unwrap().permissions();
    permissions.set_readonly(read_only);
    std::fs::set_permissions(folder, permissions).unwrap();
}

const SHORT: Duration = Duration::from_secs(3);
/// Long enough for a large brain, which runs few bursts a second
const LONG: Duration = Duration::from_secs(20);

/// Bursts a second over the given time, while `meanwhile` is called again and again
fn burst_rate(address: SocketAddr, time: Duration, meanwhile: impl Fn()) -> (f64, usize) {
    let before = burst_count(address);
    let start = Instant::now();
    let mut calls = 0;
    while start.elapsed() < time {
        meanwhile();
        calls += 1;
    }
    ((burst_count(address) - before) as f64 / start.elapsed().as_secs_f64(), calls)
}

#[test]
#[ignore = "compares speeds, so it needs a quiet computer"]
fn a_download_costs_no_burst() {
    let brain = Brain::start(essentials(), None);
    let (quiet, _) = burst_rate(brain.address, SHORT, || std::thread::sleep(Duration::from_millis(20)));
    let (busy, downloads) = burst_rate(brain.address, SHORT, || {
        brain.download();
    });
    println!("{quiet:.1} bursts a second, {busy:.1} during {downloads} downloads");
    assert!(busy > quiet * 0.98, "{quiet} {busy}");
    brain.stop();
}

#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn reference_genomes_download_the_same_after_loading_again() {
    let set = PathBuf::from(std::env::var("FEAGI_REFERENCE_SET").expect("FEAGI_REFERENCE_SET must name the folder of the reference set"));
    let mut names: Vec<PathBuf> = std::fs::read_dir(set.join("genomes"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    let (mut same, mut same_as_converted) = (0, 0);
    for path in &names {
        let bytes = converted(path).to_file_bytes().unwrap();
        let brain = Brain::start(read_genome(&bytes), None);
        let first = brain.download();
        brain.stop();
        let brain = Brain::start(read_genome(&first), None);
        let second = brain.download();
        brain.stop();
        same += usize::from(first == second);
        same_as_converted += usize::from(first == bytes);
        println!(
            "{}: {} bytes, loaded again {}, as converted {}",
            path.file_name().unwrap().to_string_lossy(),
            first.len(),
            first == second,
            first == bytes
        );
    }
    println!(
        "{same} of {} download the same after loading again, {same_as_converted} the same as converted",
        names.len()
    );
    assert_eq!((same, names.len()), (13, 13));
}

#[test]
#[ignore = "needs one large genome outside the repository: set FEAGI_LARGE_GENOME to it"]
fn a_large_genome_is_saved_in_time_while_other_requests_are_answered() {
    let path = PathBuf::from(std::env::var("FEAGI_LARGE_GENOME").expect("FEAGI_LARGE_GENOME must name a genome file"));
    let folder = std::env::temp_dir().join(format!("feagi-large-genome-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let brain = Brain::start(converted(&path), None);
    let address = brain.address;
    let file = folder.join("large.genome");
    let (quiet, _) = burst_rate(address, LONG, || std::thread::sleep(Duration::from_millis(20)));
    let done = AtomicBool::new(false);
    let (taken, slowest, asked) = std::thread::scope(|scope| {
        let others = scope.spawn(|| {
            let mut slowest = Duration::ZERO;
            let mut asked = 0;
            while !done.load(Ordering::Acquire) {
                for path in ["/v1/burst_engine/burst_counter", "/v1/genome/name"] {
                    let start = Instant::now();
                    ok(address, "GET", path, None);
                    slowest = slowest.max(start.elapsed());
                    asked += 1;
                }
            }
            (slowest, asked)
        });
        let mut taken = Duration::ZERO;
        for _ in 0..5 {
            let start = Instant::now();
            ok(address, "POST", "/v1/genome/save", Some(json!({"file_path": file})));
            taken = taken.max(start.elapsed());
        }
        done.store(true, Ordering::Release);
        let (slowest, asked) = others.join().unwrap();
        (taken, slowest, asked)
    });
    let (busy, downloads) = burst_rate(address, LONG, || {
        brain.download();
    });
    println!(
        "{} bytes: saved in {taken:?}, the slowest of {asked} other requests took {slowest:?}, {quiet:.1} bursts a second, {busy:.1} during {downloads} downloads",
        std::fs::metadata(&file).unwrap().len()
    );
    brain.stop();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(taken < Duration::from_secs(1), "{taken:?}");
    assert!(slowest < Duration::from_millis(50), "{slowest:?}");
}

//region Waiting block

const BY_PAYLOAD: &str = "/v1/genome/amalgamation_by_payload";
const BY_FILE_NAME: &str = "/v1/genome/amalgamation_by_filename";

fn waiting(address: SocketAddr) -> Value {
    ok(address, "GET", "/v1/system/health_check", None)["amalgamation_pending"].clone()
}

/// Queues the body, and gives the status and the reply
fn queue(address: SocketAddr, path: &str, body: &[u8]) -> (u16, Value) {
    let (status, _, reply) = raw(address, "POST", path, body);
    let text = String::from_utf8_lossy(&reply).into_owned();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// Places what waits below the root, and gives the ID of the new region
fn place(address: SocketAddr, queued: &Value) -> String {
    let id = queued["amalgamation_id"].as_str().unwrap();
    // Old programs send how to rewire, which nothing reads; they are not refused for it
    let path = format!(
        "/v1/genome/amalgamation_destination?circuit_origin_x=40&circuit_origin_y=0&circuit_origin_z=0&amalgamation_id={id}&rewire_mode=no_rewiring"
    );
    ok(address, "POST", &path, Some(json!({"brain_region_id": root_region(address)})));
    id.to_string()
}

/// A region with its areas by name: sizes, connections, port lists and signal types
fn by_name(address: SocketAddr, region: &str) -> Value {
    let members = ok(address, "GET", "/v1/region/regions_members", None)[region].clone();
    let map = ok(address, "GET", "/v1/cortical_area/cortical_map_detailed", None);
    let name = |id: &str| {
        let properties = ok(
            address,
            "POST",
            "/v1/cortical_area/cortical_area_properties",
            Some(json!({"cortical_id": id})),
        );
        properties["cortical_name"].as_str().unwrap().to_string()
    };
    let mut areas = serde_json::Map::new();
    for id in members["areas"].as_array().unwrap() {
        let id = id.as_str().unwrap();
        let properties = ok(
            address,
            "POST",
            "/v1/cortical_area/cortical_area_properties",
            Some(json!({"cortical_id": id})),
        );
        let targets = map[id]["cortical_mapping_dst"].as_object().cloned().unwrap_or_default();
        let targets: serde_json::Map<String, Value> = targets.into_iter().map(|(target, rules)| (name(&target), rules)).collect();
        areas.insert(
            name(id),
            json!([
                properties["cortical_dimensions"],
                properties["synapse_count"],
                properties["incoming_synapse_count"],
                targets
            ]),
        );
    }
    let ports = |list: &str| {
        members[list]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| name(id.as_str().unwrap()))
            .collect::<Vec<_>>()
    };
    let types: serde_json::Map<String, Value> = members["port_encoding"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, kind)| (name(id), kind.clone()))
        .collect();
    json!({"title": members["title"], "areas": areas, "inputs": ports("designated_inputs"), "outputs": ports("designated_outputs"), "types": types})
}

#[test]
fn a_downloaded_region_waits_and_is_placed_in_another_brain() {
    let brain = Brain::start(essentials(), None);
    let address = brain.address;
    let body = json!({"title": "Block", "parent_region_id": root_region(address), "coordinate_2d": [0, 0], "coordinate_3d": [0, 0, 0]});
    let region = ok(address, "POST", "/v1/region/region", Some(body))["region_id"]
        .as_str()
        .unwrap()
        .to_string();
    let area = |name: &str, place: i32| {
        let body = json!({"cortical_name": name, "cortical_dimensions": [2, 2, 1], "coordinates_3d": [place, 0, 0], "brain_region_id": region});
        ok(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(body))["cortical_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (input, output) = (area("In", 20), area("Out", 30));
    let encoding = json!({&input: {"kind": "Boolean", "signed": false}});
    let ports = json!({"region_id": region, "designated_inputs": [input], "designated_outputs": [output], "port_encoding": encoding});
    ok(address, "PUT", "/v1/region/region", Some(ports));
    let rule = json!({"morphology_id": "projector", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false, "plasticity_constant": 1.0, "ltp_multiplier": 1.0, "ltd_multiplier": 1.0});
    let mapping = json!({"src_cortical_area": input, "dst_cortical_area": output, "mapping_string": [rule]});
    ok(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(mapping));
    let source = by_name(address, &region);
    let file = region_file(address, &region);
    brain.stop();

    let brain = Brain::start(essentials(), None);
    let address = brain.address;
    let before = brain.download();
    let (status, reply) = queue(address, BY_PAYLOAD, &file[..file.len() / 2]);
    assert_eq!((status, &reply["error"]), (400, &json!("FileDamaged")), "{reply}");
    assert_eq!((waiting(address), brain.download()), (Value::Null, before.clone()));

    // The form that the Brain Visualizer sends (FEAGIRequests.gd, request_amalgamation_by_upload)
    let boundary = "----FeagiBoundary1766440000.1232851379";
    let head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"feagi_region.genome\"\r\nContent-Type: application/vnd.feagi.genome+json\r\n\r\n");
    let form = [head.as_bytes(), &file, format!("\r\n--{boundary}--\r\n").as_bytes()].concat();
    let mut stream = TcpStream::connect(address).unwrap();
    write!(stream, "POST /v1/genome/amalgamation_by_upload HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\n\r\n", form.len()).unwrap();
    stream.write_all(&form).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{reply}");
    let queued: Value = serde_json::from_str(body).unwrap();
    assert_eq!(queued["message"], "The circuit is waiting to be added", "{queued}");
    let pending = waiting(address);
    assert_eq!(
        (&pending["amalgamation_id"], &pending["genome_title"]),
        (&queued["amalgamation_id"], &json!("Block")),
        "{pending}"
    );
    let (status, reply) = queue(address, "/v1/genome/amalgamation_by_upload", &file);
    let text = "Another circuit is already waiting to be added. Add it or cancel it first. The brain is unchanged";
    assert_eq!((status, &reply["message"]), (400, &json!(text)), "{reply}");
    assert_eq!((waiting(address), brain.download()), (pending, before));
    let placed = place(address, &queued);
    assert_eq!(by_name(address, &placed), source);
    brain.stop();
}

#[test]
fn a_block_waits_by_file_name_or_as_an_old_genome() {
    let brain = Brain::start(essentials(), None);
    let address = brain.address;
    // Only the built-in brains have a name, and this server has no barebones one
    for body in [json!({"file_name": "test"}), json!({}), json!({"file_name": "barebones"})] {
        let (status, reply) = call(address, "POST", BY_FILE_NAME, Some(&body));
        assert_eq!((status, &reply["error"]), (400, &json!("BuiltInGenomeMissing")), "{body} {reply}");
    }
    assert_eq!(waiting(address), Value::Null);
    let queued = ok(address, "POST", BY_FILE_NAME, Some(json!({"genome_file_name": "essential"})));
    assert_eq!(waiting(address)["amalgamation_id"], queued["amalgamation_id"]);
    ok(address, "DELETE", "/v1/genome/amalgamation_cancellation", None);

    let areas = || {
        ok(address, "GET", "/v1/cortical_area/cortical_area/geometry", None)
            .as_object()
            .unwrap()
            .len()
    };
    let before = areas();
    let (status, queued) = queue(address, BY_PAYLOAD, include_bytes!("../src/feagi_migrator/tests/replay_recordings/circuit/circuit.genome"));
    assert_eq!(status, 200, "{queued}");
    assert_eq!(waiting(address)["amalgamation_id"], queued["amalgamation_id"]);
    // An old genome says what was converted, a genome file has nothing to say
    assert!(queued["conversion"].is_object(), "{queued}");
    place(address, &queued);
    assert!(areas() > before, "{before} {}", areas());
    assert_eq!(waiting(address), Value::Null);
    let (status, queued) = queue(address, BY_PAYLOAD, &essentials().to_file_bytes().unwrap());
    assert_eq!(status, 200, "{queued}");
    assert_eq!(queued["conversion"], Value::Null, "{queued}");
    ok(address, "DELETE", "/v1/genome/amalgamation_cancellation", None);
    brain.stop();
}

//endregion

#[test]
fn a_block_refused_for_its_position_is_added_when_sent_again() {
    let brain = Brain::start(essentials(), None);
    let address = brain.address;
    let root = root_region(address);
    // The interface takes small positions only, so a far one is put into an old genome, which is text
    let mut file: Value = serde_json::from_slice(include_bytes!("../src/feagi_migrator/tests/replay_recordings/circuit/circuit.genome")).unwrap();
    for (key, value) in file["blueprint"].as_object_mut().unwrap() {
        if key.ends_with("-cx-rcordx-i") {
            *value = json!(i64::MAX - 10);
        }
    }
    let file = serde_json::to_vec(&file).unwrap();
    let add = |x: i32| {
        let (status, queued) = queue(address, BY_PAYLOAD, &file);
        assert_eq!(status, 200, "{queued}");
        let id = queued["amalgamation_id"].as_str().unwrap().to_string();
        let path = format!(
            "/v1/genome/amalgamation_destination?circuit_origin_x={x}&circuit_origin_y=0&circuit_origin_z=0&amalgamation_id={id}&rewire_mode=rewire_all"
        );
        call(address, "POST", &path, Some(&json!({"brain_region_id": root})))
    };

    // The refused circuit waits no more, and is added when it is sent again for a place where it fits
    let (status, reply) = add(40);
    assert_eq!(status, 400, "{reply}");
    assert_eq!(reply["message"], "The circuit doesn't fit at this position. Add it again at another position. The brain is unchanged");
    assert_eq!(waiting(address), Value::Null);
    let (status, reply) = add(-40);
    assert_eq!(status, 200, "{reply}");
}

#[test]
fn saving_over_what_was_learned_warns_first() {
    let folder = std::env::temp_dir().join(format!("feagi-save-learned-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let brain = Brain::start(essentials(), None);
    for name in ["genome_plus", "connectome"] {
        let (status, _, file) = raw(brain.address, "GET", &format!("/v1/genome/download_{name}"), &[]);
        assert_eq!(status, 200, "{name}");
        let path = folder.join(format!("{name}.genome"));
        std::fs::write(&path, &file).unwrap();
        let save = |body: Value| call(brain.address, "POST", "/v1/genome/save", Some(&body));
        let refused = json!({
            "error": "WouldOverwriteLearnedBrain",
            "message": "This name holds a saved brain with what it learned, which was not changed. Saving over it would lose that learning. Choose another name, or choose to overwrite it",
        });
        for body in [json!({ "file_path": path }), json!({ "file_path": path, "overwrite": false })] {
            assert_eq!(save(body), (400, refused.clone()), "{name}");
            assert_eq!(std::fs::read(&path).unwrap(), file, "{name}");
        }
        let (status, saved) = save(json!({ "file_path": path, "overwrite": true }));
        assert_eq!((status, &saved["message"]), (200, &json!("Genome saved")), "{name}: {saved}");
        assert_eq!(std::fs::read(&path).unwrap(), brain.download(), "{name}");
    }
    // Only a brain file can be overwritten
    let other = folder.join("notes.genome");
    std::fs::write(&other, b"not a genome").unwrap();
    let (status, reply) = call(brain.address, "POST", "/v1/genome/save", Some(&json!({ "file_path": other, "overwrite": true })));
    assert_eq!((status, &reply["error"]), (400, &json!("WouldOverwriteAnotherFile")), "{reply}");
    assert_eq!(std::fs::read(&other).unwrap(), b"not a genome");
    brain.stop();
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Sends a file as the body, and gives the status and the reply as JSON
fn send_file(address: SocketAddr, path: &str, file: &[u8]) -> (u16, Value) {
    let (status, _, reply) = raw(address, "POST", path, file);
    (status, serde_json::from_slice(&reply).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&reply).into_owned())))
}

#[test]
fn a_file_with_what_was_learned_loads_and_is_refused_as_a_block() {
    let brain = Brain::start(essentials(), None);
    let design = brain.download();
    let forms = [("genome_plus", "IsAGenomePlus", "A Genome+ file", false), ("connectome", "IsAConnectome", "A connectome file", true)];
    for (name, refusal, named, run_state) in forms {
        let (status, _, file) = raw(brain.address, "GET", &format!("/v1/genome/download_{name}"), &[]);
        assert_eq!(status, 200, "{name}");
        let (status, reply) = send_file(brain.address, "/v1/genome/upload", &file);
        assert_eq!(status, 200, "{name}: {reply}");
        // Left out of the reply when nothing is missing
        let missing = run_state.then(|| json!({ "learned_links": false, "replay_patterns": false, "run_state": true }));
        assert_eq!(reply.get("left_out"), missing.as_ref(), "{name}");
        assert_eq!(brain.download(), design, "{name}: the design changed on the way");

        let message = format!("{named} holds a whole brain, so it can't be added as a circuit. Load it as a brain, or choose a genome file. The brain is unchanged");
        let (status, reply) = send_file(brain.address, "/v1/genome/amalgamation_by_payload", &file);
        assert_eq!((status, reply), (400, json!({ "error": refusal, "message": message })), "{name}");

        let mut damaged = file.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let before = burst_count(brain.address);
        let (status, reply) = send_file(brain.address, "/v1/genome/upload", &damaged);
        assert_eq!((status, &reply["error"]), (400, &json!("FileDamaged")), "{name}: {reply}");
        let started = Instant::now();
        while burst_count(brain.address) <= before {
            assert!(started.elapsed() < Duration::from_secs(30), "{name}: the running brain was touched");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(brain.download(), design, "{name}");
    }
    brain.stop();
}

#[test]
fn keeps_learned_forms_are_downloaded_under_their_paths() {
    let brain = Brain::start(essentials(), None);
    let paths = [
        ("/v1/genome/download_genome_plus", ("application/vnd.feagi.genomeplus", 1u8, None)),
        ("/v1/genome/download_connectome", ("application/vnd.feagi.connectome", 2, Some("run_state"))),
    ];
    for (path, (content_type, kind, left_out)) in paths {
        let (status, head, file) = raw(brain.address, "GET", path, &[]);
        assert_eq!(status, 200, "{path}: {}", String::from_utf8_lossy(&file));
        let head = head.to_ascii_lowercase();
        assert!(head.contains(&format!("content-type: {content_type}\r\n")), "{path}: {head}");
        match left_out {
            Some(left_out) => assert!(format!("{head}\r\n").contains(&format!("feagi-left-out: {left_out}\r\n")), "{path}: {head}"),
            None => assert!(!head.contains("feagi-left-out"), "{path}: {head}"),
        }
        // The file arrives as written: its kind and the checksum of its content. The designer tests decode such files
        let (header, content) = file.split_at(GENOME_FILE_HEADER_LENGTH);
        assert_eq!((&header[..8], header[11]), (&GENOME_FILE_MARKER[..], kind), "{path}");
        assert_eq!(header[12..], crc32fast::hash(content).to_le_bytes(), "{path}");
    }
    ok(brain.address, "POST", "/v1/genome/reset", None);
    for (path, _) in paths {
        let refused = json!({"error": "NoGenome", "message": "There is no brain. Load a brain"});
        assert_eq!(call(brain.address, "GET", path, None), (409, refused), "{path}");
    }
    brain.stop();
}
