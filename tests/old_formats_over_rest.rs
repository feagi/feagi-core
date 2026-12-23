//! The status, content type and body of every reply that the old interface wrote differently from its message, and of
//! every old form of a request, compared byte for byte with `old_formats_over_rest/recorded.txt`
//!
//! What differs from run to run is made the same first: region IDs, the IDs of areas made here, the burst counter and
//! the version are named, and the members of a json object (a map of the server has no order) and the elements of
//! the lists marked so are sorted, each keeping its own text
#![cfg(feature = "runtime_feagi_design_server")]

use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_genome::basis::brain_region_ports::RegionPorts;
use feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

type FIQ = FeagiIndexQuantizationLegacy;

const POWER: &str = "X19fcG93ZXI=";

/// The essentials genome with one more region: an area that is an input port of it, one that is an output port, and a memory area that is
/// an input port, in this order. Also the ID of that region
fn genome() -> (GenomeStorageLite<FIQ>, [String; 3], String) {
    let mut builder = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(1000.0).unwrap());
    let root = *builder.get_root_region_id();
    let named = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let region = builder
        .add_brain_region(named("Ported"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    let mut interconnect = |name: &str| {
        let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
            FIQ,
            <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<FIQ>,
        >();
        generator.neuron_layout =
            NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
                2, 2, 1, 1,
            ]));
        let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<
            NMNeurogenesisGeneratorTag<FIQ>,
        >(generator);
        let spawning = CSTProcessingInterconnect::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(neurogenesis, ());
        builder
            .add_cortical_area_with_spawning_request(named(name), Default::default(), region, spawning)
            .unwrap()
    };
    let (fed, feeding) = (interconnect("Fed"), interconnect("Feeding"));
    let memory_request = CSTProcessingMemory::new_default_spawning_request_for::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(());
    let memory = builder
        .add_cortical_area_with_spawning_request(named("memory"), Default::default(), region, memory_request)
        .unwrap();
    builder
        .set_region_ports(region, RegionPorts::new(vec![fed, memory], vec![feeding], Vec::new()))
        .unwrap();
    let ids = [fed, feeding, memory].map(|id| id.to_base_64().to_string());
    (builder.export_as_storage_genome_lite(), ids, region.to_uuid_string())
}

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

/// Sends one HTTP request with exactly this body, and gives the status, content type and body of the reply
fn send(address: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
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
    let (headers, body) = response.split_once("\r\n\r\n").expect("response has a body");
    let content_type = headers
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-type:")
                .map(|kind| kind.trim().to_string())
        })
        .unwrap_or_default();
    (status, content_type, body.to_string())
}

/// The parts of `inner` between the commas that are not inside a text or brackets
fn parts(inner: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut start, mut in_text, mut escaped) = (Vec::new(), 0, 0, false, false);
    for (index, byte) in inner.bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            _ if in_text => {}
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(&inner[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if !inner.is_empty() {
        parts.push(&inner[start..]);
    }
    parts
}

/// `text` with the members of every object sorted, and the elements of every list if `lists` is set
fn ordered(text: &str, lists: bool) -> String {
    let (Some(open), Some(close)) = (text.chars().next(), text.chars().last()) else {
        return String::new();
    };
    let value_of = |part: &str| match part.find("\":") {
        Some(colon) if open == '{' => format!("{}{}", &part[..colon + 2], ordered(&part[colon + 2..], lists)),
        _ => ordered(part, lists),
    };
    if !matches!((open, close), ('{', '}') | ('[', ']')) {
        return text.to_string();
    }
    let mut members: Vec<String> = parts(&text[1..text.len() - 1]).into_iter().map(value_of).collect();
    if open == '{' || lists {
        members.sort();
    }
    format!("{open}{}{close}", members.join(","))
}

struct Recording {
    address: SocketAddr,
    /// What differs from run to run, and the name it is written as
    names: Vec<(String, &'static str)>,
    replies: String,
}

/// If the elements of the lists of a reply come from a map, so in any order
#[derive(Clone, Copy)]
enum Lists {
    InOrder,
    AnyOrder,
}

use Lists::{AnyOrder, InOrder};

impl Recording {
    fn named(&self, text: &str) -> String {
        let mut text = self.names.iter().fold(text.to_string(), |text, (from, to)| text.replace(from, to));
        // Custom areas (`AQ`) and unit areas (`Ag`) get new IDs in every run
        let mut start = 0;
        while let Some(found) = text[start..].find("AQ").into_iter().chain(text[start..].find("Ag")).min() {
            let first = start + found;
            let is_area = text
                .get(first..first + 12)
                .is_some_and(|id| id.ends_with('=') && id[..11].bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+/_-".contains(&byte)));
            if is_area {
                text.replace_range(first..first + 12, "<area>");
            }
            start = first + 2;
        }
        // The regions the genome builder made have new IDs in every run
        let mut start = 0;
        while let Some(found) = text[start..].find('-') {
            let first = (start + found).saturating_sub(8);
            let is_uuid = text.get(first..first + 36).is_some_and(|id| {
                id.bytes().enumerate().all(|(at, byte)| {
                    if matches!(at, 8 | 13 | 18 | 23) {
                        byte == b'-'
                    } else {
                        byte.is_ascii_hexdigit()
                    }
                })
            });
            if is_uuid {
                text.replace_range(first..first + 36, "<uuid>");
                start = first;
            } else {
                start += found + 1;
            }
        }
        text
    }

    fn take(&mut self, lists: Lists, method: &str, path: &str, body: &str) -> String {
        let (status, content_type, reply) = send(self.address, method, path, body);
        let shown = ordered(&self.named(&reply), matches!(lists, AnyOrder));
        let shown = shown.trim_end_matches(['\r', '\n']);
        let request = self.named(&format!("{method} {path} {body}"));
        writeln!(self.replies, "{request}\n  {status} {content_type} {shown}").unwrap();
        reply
    }

    /// The ID in the reply of a call that makes an area, which is given a name from here on
    fn area(&mut self, name: &'static str, path: &str, body: &str) -> String {
        let (status, _, reply) = send(self.address, "POST", path, body);
        assert_eq!(status, 200, "{reply}");
        let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
        let id = reply["cortical_id"].as_str().expect("an ID").to_string();
        // Written as in json, where the server escapes `/`
        self.names.push((id.replace('/', "\\/"), name));
        self.names.push((id.clone(), name));
        self.names.push((query(&id), name));
        id
    }
}

/// `id` as a URL query takes it
fn query(id: &str) -> String {
    id.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D")
}

type Brain = (DesignerBrainServerWorker, Recording, [String; 3], String);

/// A running brain server of [`genome`], with its IDs named in what is recorded
fn started() -> Brain {
    let (genome, [fed, feeding, memory], region) = genome();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
        genome_gate: &vec![feagi_genome::genome_worker::genome_server::genome_load::GenomeGate::new()].leak()[0],
    };
    let brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let start = std::time::Instant::now();
    while !send(address, "GET", "/v1/burst_engine/status", "").2.contains("\"active\":true") {
        assert!(start.elapsed() < core::time::Duration::from_secs(60), "the engine never answered");
    }
    let mut record = Recording {
        address,
        names: vec![(region.clone(), "<region>"), (env!("CARGO_PKG_VERSION").to_string(), "<version>")],
        replies: String::new(),
    };
    for (id, name) in [(&fed, "<fed>"), (&feeding, "<feeding>"), (&memory, "<memory>")] {
        record.names.push((id.clone(), name));
    }
    (brain, record, [fed, feeding, memory], region)
}

/// Compares with what was recorded, and writes what differs to `name`
fn assert_recorded(replies: &str, recorded: &str, name: &str) {
    if replies != recorded {
        let written = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&written, replies).unwrap();
        let first = replies.lines().zip(recorded.lines()).find(|(reply, expected)| reply != expected);
        panic!(
            "replies differ from the recorded ones, first: {first:?}. All are in {}",
            written.display()
        );
    }
}

#[test]
fn old_formats_are_answered_as_recorded() {
    let (mut brain, mut record, [fed, feeding, memory], region) = started();
    let address = record.address;
    let rule = r#"[{"morphology_id":"All to All","morphology_scalar":[1,1,1],"postSynapticCurrent_multiplier":1,"plasticity_flag":false}]"#;
    let (status, _, mapped) = send(
        address,
        "PUT",
        "/v1/cortical_mapping/mapping_properties",
        &format!(r#"{{"src_cortical_area":"{feeding}","dst_cortical_area":"{fed}","mapping_string":{rule}}}"#),
    );
    assert_eq!(status, 200, "{mapped}");

    // Every reply the old interface did not wrap, but for those with a list whose order a map gives
    for (lists, path) in [
        (AnyOrder, "/v1/cortical_area/ipu"),
        (AnyOrder, "/v1/cortical_area/opu"),
        (InOrder, "/v1/cortical_area/cortical_id_name_mapping"),
        (InOrder, "/v1/cortical_area/cortical_types"),
        (InOrder, "/v1/cortical_area/cortical_locations_2d"),
        (InOrder, "/v1/cortical_area/cortical_visibility"),
        (AnyOrder, "/v1/connectome/properties/mappings"),
        (InOrder, "/v1/connectome/properties/dimensions"),
        (InOrder, "/v1/connectome/synapse_count"),
        (InOrder, "/v1/burst_engine/simulation_timestep"),
        (AnyOrder, "/v1/region/regions"),
        (InOrder, "/v1/region/region_titles"),
        (AnyOrder, "/v1/genome/circuits"),
        (AnyOrder, "/v1/cortical_mapping/mapping_list"),
        (AnyOrder, "/v1/morphology/morphology_types"),
        (AnyOrder, "/v1/morphology/list/types"),
        (InOrder, "/v1/modulator/types"),
        (InOrder, "/v1/neuroplasticity/plasticity_queue_depth"),
        (InOrder, "/v1/system/cortical_area_visualization_skip_rate"),
        (InOrder, "/v1/system/cortical_area_visualization_suppression_threshold"),
        (InOrder, "/v1/system/version"),
        (InOrder, "/v1/system/versions"),
        (InOrder, "/v1/agent/list"),
    ] {
        record.take(lists, "GET", path, "");
    }
    let (status, content_type, count) = send(address, "GET", "/v1/burst_engine/burst_counter", "");
    let counted = if count.trim().parse::<u64>().is_ok() { "<bursts>" } else { count.trim() };
    writeln!(record.replies, "GET /v1/burst_engine/burst_counter \n  {status} {content_type} {counted}").unwrap();

    record.take(InOrder, "POST", "/v1/cortical_area/cortical_name_location", r#"{"cortical_name":"Fed"}"#);
    record.take(
        InOrder,
        "POST",
        "/v1/cortical_area/cortical_name_location",
        r#"{"cortical_name":"Nobody"}"#,
    );
    record.take(
        InOrder,
        "POST",
        "/v1/cortical_mapping/mapping_properties",
        &format!(r#"{{"src_cortical_area":"{feeding}","dst_cortical_area":"{fed}"}}"#),
    );
    record.take(
        InOrder,
        "POST",
        "/v1/cortical_mapping/mapping_properties",
        &format!(r#"{{"src_cortical_area":"{POWER}","dst_cortical_area":"{POWER}"}}"#),
    );
    record.take(AnyOrder, "POST", "/v1/morphology/morphology_usage", r#"{"morphology_name":"All to All"}"#);
    record.take(InOrder, "POST", "/v1/morphology/morphology_usage", r#"{"morphology_name":"none"}"#);

    // A number alone, and in its object
    let depth = "/v1/neuroplasticity/plasticity_queue_depth";
    for body in ["4", r#"{"depth":5}"#, r#""6""#, "4.5", "[7]", "null", "", "{}", "junk"] {
        record.take(InOrder, "PUT", depth, body);
    }
    // The URL beside a body
    record.take(InOrder, "PUT", &format!("{depth}?depth=8"), "{}");
    record.take(InOrder, "PUT", &format!("{depth}?depth=8"), r#"{"depth":9}"#);
    record.take(InOrder, "PUT", &format!("{depth}?depth=8"), "9");
    record.take(InOrder, "PUT", &format!("{depth}?depth=8"), "");

    // The old names of a rename. Which name was used shows in the refusal
    let rename = "/v1/morphology/rename";
    for body in [
        r#"{"old_morphology_name":"none","new_morphology_name":"other"}"#,
        r#"{"old_morphology_id":"none","new_morphology_id":"other"}"#,
        r#"{"old_morphology_name":"All to All","new_morphology_id":"other"}"#,
        r#"{"old_morphology_id":"none","old_morphology_name":"All to All","new_morphology_name":"other"}"#,
        r#"{"old_morphology_id":"All to All","old_morphology_name":"none","new_morphology_name":"other","new_morphology_id":"Projector"}"#,
        r#"{"old_morphology_id":null,"old_morphology_name":"none","new_morphology_name":"other"}"#,
        r#"{"old_morphology_name":"none","new_morphology_name":"other","unknown":1}"#,
        r#"{"old_morphology_name":1,"new_morphology_name":"other"}"#,
        r#"{"old_morphology_name":"none"}"#,
        r#"["none","other"]"#,
        "{}",
        "junk",
    ] {
        record.take(InOrder, "PUT", rename, body);
    }
    record.take(
        InOrder,
        "PUT",
        &format!("{rename}?new_morphology_id=other"),
        r#"{"old_morphology_id":"none"}"#,
    );
    record.take(
        InOrder,
        "PUT",
        &format!("{rename}?new_morphology_id=other"),
        r#"{"old_morphology_name":"none"}"#,
    );

    // A call without a payload takes any body
    for body in ["{}", "[1]", r#""text""#, "junk", ""] {
        record.take(InOrder, "POST", "/v1/burst_engine/hold", body);
    }
    record.take(InOrder, "POST", "/v1/burst_engine/resume?nothing=1", "junk");
    record.take(InOrder, "POST", "/v1/connectome/neurons/batch", r#"[{"a":1}]"#);
    record.take(InOrder, "POST", "/v1/cortical_mapping/batch_update", r#"[{"a":"b"}]"#);
    record.take(InOrder, "POST", "/v1/genome/append-file", r#""not a form""#);
    record.take(
        InOrder,
        "POST",
        "/v1/genome/amalgamation_destination?amalgamation_id=none",
        r#"{"circuit_origin_x":1,"circuit_origin_y":2,"circuit_origin_z":3,"brain_region_id":"none"}"#,
    );

    // The name of a modulator in the URL, and the replies without a body
    record.take(InOrder, "POST", "/v1/modulator/modulator?modulator_id=Gate", r#"{"type":"synaptic.gate","magnitude_percent":100.0,"effect_duration_bursts":3,"rest_bursts":0,"graded":false,"driver_cortical_id":"X19fcG93ZXI="}"#);
    record.take(InOrder, "PUT", "/v1/modulator/modulator?modulator_id=Gate", r#"{"type":"synaptic.gate","magnitude_percent":50.0,"effect_duration_bursts":3,"rest_bursts":0,"graded":false,"driver_cortical_id":"X19fcG93ZXI="}"#);
    record.take(
        InOrder,
        "PUT",
        "/v1/modulator/rename",
        r#"{"old_modulator_id":"Gate","new_modulator_id":"Door"}"#,
    );
    record.take(
        InOrder,
        "PUT",
        "/v1/modulator/rename",
        r#"{"old_modulator_id":"Gate","new_modulator_id":"Door"}"#,
    );
    record.take(InOrder, "DELETE", "/v1/modulator/modulator?modulator_id=Door&force=false", "");
    record.take(InOrder, "DELETE", "/v1/modulator/modulator?modulator_id=Door", "");
    record.take(InOrder, "DELETE", "/v1/modulator/modulator", r#"{"modulator_id":"Door"}"#);
    record.take(InOrder, "DELETE", "/v1/modulator/modulator", "");

    // Lists of areas alone, and in their objects
    let custom = |name: &str, x: i32| {
        format!(r#"{{"cortical_name":"{name}","cortical_dimensions":[1,1,1],"coordinates_3d":[{x},900,0],"brain_region_id":"{region}"}}"#)
    };
    let made: Vec<String> = ["<first>", "<second>", "<third>", "<fourth>", "<fifth>"]
        .into_iter()
        .zip(0..)
        .map(|(name, x)| record.area(name, "/v1/cortical_area/custom_cortical_area", &custom(name, x * 9)))
        .collect();
    let many = "/v1/cortical_area/multi/cortical_area_properties";
    for body in [
        format!(r#"["{}"]"#, made[0]),
        format!(r#"["{}","{}"]"#, made[0], made[1]),
        format!(r#"{{"cortical_id_list":["{}"]}}"#, made[0]),
        "[]".to_string(),
        r#"["not an ID"]"#.to_string(),
        r#""text""#.to_string(),
        format!(r#"[["{}"]]"#, made[0]),
    ] {
        record.take(InOrder, "POST", many, &body);
    }
    record.take(InOrder, "POST", &format!("{many}?cortical_id_list=none"), &format!(r#"["{}"]"#, made[0]));
    let multi = "/v1/cortical_area/multi/cortical_area";
    record.take(InOrder, "DELETE", multi, "[]");
    record.take(InOrder, "DELETE", multi, r#"["not an ID"]"#);
    record.take(InOrder, "DELETE", multi, &format!(r#"["{}","{}"]"#, made[0], made[1]));
    record.take(InOrder, "DELETE", multi, &format!(r#"{{"cortical_ids":["{}"]}}"#, made[2]));
    record.take(InOrder, "DELETE", multi, "");
    // Without a body the URL is read
    record.take(
        InOrder,
        "DELETE",
        &format!("/v1/cortical_area/cortical_area?cortical_id={}", query(&made[3])),
        "",
    );
    record.take(
        InOrder,
        "DELETE",
        "/v1/cortical_area/cortical_area",
        &format!(r#"{{"cortical_id":"{}"}}"#, made[4]),
    );
    record.take(
        InOrder,
        "DELETE",
        "/v1/cortical_mapping/mapping",
        &format!(r#"{{"src_cortical_area":"{POWER}","dst_cortical_area":"{POWER}"}}"#),
    );
    record.take(
        InOrder,
        "DELETE",
        &format!(
            "/v1/cortical_mapping/mapping?src_cortical_area={}&dst_cortical_area={}",
            query(POWER),
            query(POWER)
        ),
        "",
    );

    // A new unit leaves out what did not happen, and its areas keep their nulls
    let unit = |devices: u32, forget: &str| {
        format!(
            r#"{{"cortical_id":"imis","cortical_type":"IPU","group_id":0,"device_count":{devices},"coordinates_3d":[0,0,0],"per_device_dimensions":[4,1,10],"data_type_configs_by_subunit":{{"0":10}}{forget}}}"#
        )
    };
    let units = "/v1/cortical_area/cortical_area";
    let new_unit = record.take(AnyOrder, "POST", units, &unit(1, ""));
    record.take(InOrder, "POST", units, &unit(1, ""));
    let new_unit: serde_json::Value = serde_json::from_str(&new_unit).unwrap();
    let id = new_unit["cortical_id"].as_str().expect("an ID").to_string();
    let episodic = r#"[{"morphology_id":"episodic_memory","morphology_scalar":[1,1,1],"postSynapticCurrent_multiplier":1,"plasticity_flag":false}]"#;
    let (status, _, mapped) = send(
        address,
        "PUT",
        "/v1/cortical_mapping/mapping_properties",
        &format!(r#"{{"src_cortical_area":"{id}","dst_cortical_area":"{memory}","mapping_string":{episodic}}}"#),
    );
    assert_eq!(status, 200, "{mapped}");
    // Refused, then with what was forgotten and resized
    record.take(InOrder, "POST", units, &unit(2, ""));
    record.take(InOrder, "POST", units, &unit(2, r#","forget_memories":true"#));
    record.take(InOrder, "POST", units, &unit(0, ""));
    record.take(InOrder, "POST", units, "junk");

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");

    assert_recorded(&record.replies, include_str!("old_formats_over_rest/recorded.txt"), "old_formats.txt");
}

/// One value of every kind of json, as a program could send it where another is expected
const VALUES: [&str; 14] = [
    r#""x""#,
    r#""a/b \"c\"""#,
    "7",
    "-7",
    "1.5",
    "1.0",
    "-0.0",
    "1e20",
    "18446744073709551615",
    "true",
    "null",
    "[1]",
    "[]",
    r#"{"a":1}"#,
];

#[test]
fn values_of_a_wrong_kind_are_answered_as_recorded() {
    let (mut brain, mut record, [fed, feeding, memory], region) = started();
    let area = "/v1/region/region";
    let edit = |port: &str| format!(r#"{{"region_id":"{region}",{port}}}"#);
    let entry = |fields: &str| edit(&format!(r#""port_encoding":{{"{fed}":{fields}}}"#));
    let created = |fields: &str| format!(r#"{{"title":"New","coordinate_2d":[0,0],"coordinate_3d":[0,0,0],"port_encoding":{{"{fed}":{fields}}}}}"#);
    for value in VALUES {
        for field in ["kind", "signed", "frame", "positioning", "source"] {
            record.take(InOrder, "PUT", area, &entry(&format!(r#"{{"{field}":{value}}}"#)));
        }
        record.take(InOrder, "POST", area, &created(&format!(r#"{{"source":{value},"kind":7}}"#)));
        record.take(InOrder, "PUT", area, &entry(value));
        record.take(InOrder, "PUT", area, &edit(&format!(r#""port_encoding":{value}"#)));
        record.take(InOrder, "PUT", area, &edit(&format!(r#""designated_inputs":{value}"#)));
        record.take(InOrder, "PUT", area, &edit(&format!(r#""designated_outputs":[{value}]"#)));
        record.take(InOrder, "PUT", area, &edit(&format!(r#""region_type":{value}"#)));
        record.take(InOrder, "PUT", area, &edit(&format!(r#""colour":{value}"#)));
        record.take(InOrder, "POST", "/v1/evolution/config", &format!(r#"{{"config":{value}}}"#));
        record.take(InOrder, "POST", "/v1/training/shock", &format!(r#"{{"shock":{value}}}"#));
    }
    for fields in [
        r#"{"zebra":null,"colour":1}"#,
        r#"{"zebra":1,"source":"author"}"#,
        r#"{"colour":1,"source":"author"}"#,
        r#"{"source":"author","kind":"Wobbly"}"#,
        r#"{"kind":"Misc","signed":1,"frame":2}"#,
    ] {
        record.take(InOrder, "PUT", area, &entry(fields));
        record.take(InOrder, "POST", area, &created(fields));
    }

    let morphology = "/v1/morphology/morphology";
    let pair = r#"[[[1,"*","?"],["?+1","1..3","!"]]]"#;
    let parameters = [
        format!(r#"{{"patterns":{pair}}}"#),
        format!(r#"{{"patterns":{pair},"vectors":[[1,0,0]]}}"#),
        format!(r#"{{"patterns":{pair},"other":1}}"#),
        format!("[{pair}]"),
        pair.to_string(),
        r#"{"patterns":[]}"#.to_string(),
        r#"{"patterns":null}"#.to_string(),
        r#"{"patterns":[1]}"#.to_string(),
        r#"{"patterns":[[[null,"*","*"],["*","*","*"]]]}"#.to_string(),
        r#"{"patterns":[[["*",{"a":1},"*"],["*","*","*"]]]}"#.to_string(),
        r#"{"patterns":[[["*","*",1.5],["*","*","*"]]]}"#.to_string(),
        r#"{"patterns":[[["*","*","*"],[-1,"*","*"]]]}"#.to_string(),
        r#"{"patterns":[[["*","*","*"],["x","*",true]]]}"#.to_string(),
        r#"{"vectors":[[1,0,-1]]}"#.to_string(),
        r#"{"vectors":[[1,0,-1]],"other":1}"#.to_string(),
        r#"{"vectors":[[3000000000,0,0]]}"#.to_string(),
        r#"{"vectors":[[1.0,0,0]]}"#.to_string(),
        r#"{"vectors":[[0,0]]}"#.to_string(),
        r#"{"vectors":null}"#.to_string(),
        r#"{"vectors":[]}"#.to_string(),
        "[[1,2,3],[0,0,1]]".to_string(),
        "[[]]".to_string(),
        "[]".to_string(),
        "[5]".to_string(),
        "[null]".to_string(),
        "{}".to_string(),
        r#"{"seed":5}"#.to_string(),
        r#"{"seed":null}"#.to_string(),
        r#"{"seed":-5}"#.to_string(),
        r#"{"seed":5,"other":1}"#.to_string(),
        r#"{"functions":[]}"#.to_string(),
        r#""functions""#.to_string(),
        "5".to_string(),
        "null".to_string(),
    ];
    for kind in ["patterns", "vectors", "randomizer", "composite", "functions"] {
        for (at, parameters) in parameters.iter().enumerate() {
            let name = format!("{kind} {at}");
            let body = format!(r#"{{"morphology_name":"{name}","morphology_type":"{kind}","morphology_parameters":{parameters}}}"#);
            record.take(InOrder, "POST", morphology, &body);
        }
    }
    for body in [
        r#"{"morphology_name":"m","morphology_type":"vectors"}"#,
        r#"{"morphology_name":"patterns 0","morphology_type":"patterns","morphology_parameters":{"patterns":[1]}}"#,
        r#"{"morphology_name":"patterns 0","morphology_type":"vectors","morphology_parameters":{"vectors":[[0,0,1]]}}"#,
    ] {
        record.take(InOrder, "PUT", morphology, body);
    }
    for name in ["patterns 0", "vectors 13", "randomizer 26", "All to All"] {
        let named = format!(r#"{{"morphology_name":"{name}"}}"#);
        record.take(InOrder, "POST", "/v1/morphology/morphology_properties", &named);
        record.take(InOrder, "GET", &format!("/v1/morphology/info/{}", name.replace(' ', "%20")), "");
    }

    let cortical_area = "/v1/cortical_area/cortical_area";
    let edited = |id: &str, changes: &str| format!(r#"{{"cortical_id":"{id}",{changes}}}"#);
    for value in VALUES {
        record.take(InOrder, "PUT", cortical_area, &edited(&fed, &format!(r#""cortical_dimensions":{value}"#)));
        record.take(
            InOrder,
            "PUT",
            cortical_area,
            &edited(&fed, &format!(r#""rate_modulated_leak":{{"arm_epoch":{value}}}"#)),
        );
    }
    record.take(
        InOrder,
        "PUT",
        cortical_area,
        &edited(&fed, r#""rate_modulated_leak":{"zebra":1,"colour":2,"none":null}"#),
    );
    for changes in [
        r#""neuron_leak_coefficient":2.0"#,
        r#""neuron_excitability":-1,"neuron_refractory_period":20000000,"neuron_consecutive_fire_count":70000,"neuron_snooze_period":20000000"#,
        r#""neuron_leak_coefficient":0.1,"neuron_fire_threshold":1.1,"neuron_post_synaptic_potential":0.3,"cortical_sub_group":"a/b","neuron_fire_threshold_increment":[0.1,0.2,0.3]"#,
    ] {
        record.take(InOrder, "PUT", cortical_area, &edited(&fed, changes));
    }

    let unit = r#"{"cortical_id":"imis","cortical_type":"IPU","group_id":0,"device_count":1,"coordinates_3d":[0,0,0],"per_device_dimensions":[4,1,10],"data_type_configs_by_subunit":{"0":10}}"#;
    let (status, _, made) = send(record.address, "POST", cortical_area, unit);
    assert_eq!(status, 200, "{made}");
    let made: serde_json::Value = serde_json::from_str(&made).unwrap();
    let sensor = made["cortical_id"].as_str().expect("an ID").to_string();
    record.names.push((query(&sensor), "<sensor>"));
    record.names.push((sensor.replace('/', "\\/"), "<sensor>"));
    record.names.push((sensor.clone(), "<sensor>"));
    for (id, name) in [(&fed, "<fed>"), (&feeding, "<feeding>"), (&memory, "<memory>")] {
        record.names.push((query(id), name));
    }
    let gate = r#"{"type":"neuro.leak","magnitude_percent":100.0,"effect_duration_bursts":3,"rest_bursts":0,"graded":false,"driver_cortical_id":"X19fcG93ZXI="}"#;
    record.take(InOrder, "POST", "/v1/modulator/modulator?modulator_id=Gate", gate);
    record.take(
        InOrder,
        "PUT",
        cortical_area,
        &edited(&fed, r#""modulators":["Gate"],"cortical_sub_group":"a/b""#),
    );
    for id in [&fed, &feeding, &memory, &POWER.to_string(), &sensor] {
        record.take(
            InOrder,
            "GET",
            &format!("/v1/cortical_area/parameter_schema?cortical_id={}", query(id)),
            "",
        );
    }
    record.take(InOrder, "GET", "/v1/cortical_area/parameter_schema", "");

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
    assert_recorded(
        &record.replies,
        include_str!("old_formats_over_rest/typed_values.txt"),
        "typed_values.txt",
    );
}

const AREA: &str = "/v1/cortical_area/cortical_area";
const AREAS: &str = "/v1/cortical_area/multi/cortical_area";
const PROPERTIES: &str = "/v1/cortical_area/cortical_area_properties";

/// The properties of an area
fn properties(address: SocketAddr, id: &str) -> serde_json::Value {
    let (status, _, reply) = send(address, "POST", PROPERTIES, &format!(r#"{{"cortical_id":"{id}"}}"#));
    assert_eq!(status, 200, "{reply}");
    serde_json::from_str(&reply).unwrap()
}

/// A sensor area made here, named `<sensor>` in what is recorded
fn sensor(record: &mut Recording) -> String {
    let unit = r#"{"cortical_id":"imis","cortical_type":"IPU","group_id":0,"device_count":1,"coordinates_3d":[0,0,0],"per_device_dimensions":[4,1,10],"data_type_configs_by_subunit":{"0":10}}"#;
    let (status, _, made) = send(record.address, "POST", AREA, unit);
    assert_eq!(status, 200, "{made}");
    let made: serde_json::Value = serde_json::from_str(&made).unwrap();
    let id = made["cortical_id"].as_str().expect("an ID").to_string();
    record.names.push((query(&id), "<sensor>"));
    record.names.push((id.replace('/', "\\/"), "<sensor>"));
    record.names.push((id.clone(), "<sensor>"));
    id
}

impl Recording {
    /// Edits an area, and writes what the property `read_as` is after it
    fn edited(&mut self, id: &str, changes: &str, read_as: &str) {
        self.take(InOrder, "PUT", AREA, &format!(r#"{{"cortical_id":"{id}",{changes}}}"#));
        let held = self.named(&properties(self.address, id)[read_as].to_string());
        writeln!(self.replies, "  {read_as} {held}").unwrap();
    }

    /// Records on one line the reply to a labelled edit: its status, and what a refusal says
    fn labelled(&mut self, label: &str, path: &str, body: &str) {
        let (status, _, reply) = send(self.address, "PUT", path, body);
        let said = match serde_json::from_str::<serde_json::Value>(&reply) {
            Ok(_) if status == 200 => String::new(),
            Ok(refusal) => refusal.get("error_data").unwrap_or(&refusal["message"]).to_string(),
            Err(_) => reply,
        };
        let line = self.named(&format!("{label}: {status} {said}"));
        writeln!(self.replies, "{}", line.trim_end()).unwrap();
    }
}

#[test]
fn old_edit_keys_are_taken_as_recorded() {
    let (mut brain, mut record, [fed, feeding, memory], region) = started();

    // Every other name of a key, and the forms of values the old interface took
    for (changes, read_as) in [
        (r#""name":"Renamed""#, "cortical_name"),
        (r#""position":{"x":1,"y":2,"z":3}"#, "coordinates_3d"),
        (r#""coordinates":[4,5,6]"#, "coordinates_3d"),
        (r#""coordinate_3d":{"x":7,"y":8,"z":9}"#, "coordinates_3d"),
        (r#""coordinates_3d":{"x":7,"y":8,"z":10}"#, "coordinates_3d"),
        (r#""coordinate_2d":{"x":7,"y":8}"#, "coordinates_2d"),
        (r#""coordinates_2d":{"x":9,"y":10}"#, "coordinates_2d"),
        (r#""coordinates_2d":{"x":9}"#, "coordinates_2d"),
        (r#""coordinate_2d":[null,1]"#, "coordinates_2d"),
        (r#""dimensions":{"x":2,"y":2,"z":1}"#, "cortical_dimensions"),
        (r#""cortical_dimensions":[2.0,2.0,1.0]"#, "cortical_dimensions"),
        (r#""cortical_neuron_per_vox_count":1.0"#, "neurons_per_voxel"),
        (r#""per_voxel_neuron_cnt":1"#, "neurons_per_voxel"),
        (r#""neuron_density":2"#, "neurons_per_voxel"),
        (r#""neurons_per_voxel":1.5"#, "neurons_per_voxel"),
        (r#""firing_threshold":3.0"#, "neuron_fire_threshold"),
        (r#""firing_threshold_limit":9.0"#, "neuron_firing_threshold_limit"),
        (r#""firing_threshold_increment":0.5"#, "neuron_fire_threshold_increment"),
        (
            r#""neuron_fire_threshold_increment":{"x":1.0,"y":2.0,"z":3.0}"#,
            "neuron_fire_threshold_increment",
        ),
        (r#""firing_threshold_increment_x":4.0"#, "neuron_fire_threshold_increment"),
        (r#""firing_threshold_increment_y":5.0"#, "neuron_fire_threshold_increment"),
        (r#""firing_threshold_increment_z":6.0"#, "neuron_fire_threshold_increment"),
        (r#""refractory_period":1"#, "neuron_refractory_period"),
        (r#""refrac":2.0"#, "neuron_refractory_period"),
        (r#""leak_coefficient":0.5"#, "neuron_leak_coefficient"),
        (r#""leak":0.25"#, "neuron_leak_coefficient"),
        (r#""leak_variability":0.125"#, "neuron_leak_variability"),
        (r#""consecutive_fire_cnt_max":6"#, "neuron_consecutive_fire_count"),
        (r#""consecutive_fire_count":7.0"#, "neuron_consecutive_fire_count"),
        (r#""snooze_length":4"#, "neuron_snooze_period"),
        (r#""snooze_period":5.0"#, "neuron_snooze_period"),
        (r#""mp_charge_accumulation":true"#, "neuron_mp_charge_accumulation"),
        (r#""excitability":0.5"#, "neuron_excitability"),
        (r#""postsynaptic_current":2.0"#, "neuron_post_synaptic_potential"),
        (r#""postsynaptic_current_max":4.0"#, "neuron_post_synaptic_potential_max"),
        (r#""degeneration":0.5"#, "neuron_degeneracy_coefficient"),
        (r#""psp_uniform_distribution":false"#, "neuron_psp_uniform_distribution"),
        (r#""mp_driven_psp":true"#, "neuron_mp_driven_psp"),
        // Both names, null under either, and a value of another kind
        (r#""name":"a","cortical_name":"b""#, "cortical_name"),
        (r#""name":null,"cortical_name":"b""#, "cortical_name"),
        (r#""refrac":1,"refractory_period":1"#, "neuron_refractory_period"),
        (r#""name":null"#, "cortical_name"),
        (r#""name":7"#, "cortical_name"),
        (r#""refrac":1.5"#, "neuron_refractory_period"),
        (r#""requester_agent_id":"somebody","leak":0.5"#, "neuron_leak_coefficient"),
        (r#""spike_train":true"#, "spike_train"),
        (
            r#""neuron_constant_leak":0.5,"rate_modulated_leak":{"enabled":true,"arm_epoch":2}"#,
            "cortical_name",
        ),
        (r#""sensory_hold_last_frame":true"#, "cortical_name"),
    ] {
        record.edited(&fed, changes, read_as);
    }
    for changes in [
        r#""init_lifespan":9.0"#,
        r#""neuron_init_lifespan":10.0"#,
        r#""lifespan_growth_rate":3"#,
        r#""longterm_mem_threshold":200.0"#,
        r#""temporal_depth":1.0"#,
        r#""memory_neuron_cap":100.0"#,
    ] {
        record.edited(&memory, changes, "neuron_init_lifespan");
    }
    let sensor = sensor(&mut record);
    for changes in [
        r#""group_id":"0""#,
        r#""group_id":1.0"#,
        r#""group_id":1.5"#,
        r#""dev_count":1.0"#,
        r#""cortical_dimensions_per_device":{"x":4,"y":1,"z":10}"#,
        r#""sensory_hold_last_frame":false"#,
    ] {
        record.edited(&sensor, changes, "sensory_hold_last_frame");
    }

    // Several areas, with the old names for all of them and for one
    let many = |changes: &str| format!(r#"{{"cortical_id_list":["{fed}","{feeding}"],{changes}}}"#);
    for changes in [
        r#""leak":0.5,"requester_agent_id":"somebody""#.to_string(),
        format!(r#""leak":0.25,"{fed}":{{"refrac":3,"position":{{"x":1,"y":1,"z":1}}}}"#),
        format!(r#""{fed}":{{"name":"a","cortical_name":"b"}}"#),
        format!(r#""{fed}":{{"name":null,"spike_train":null}}"#),
        format!(r#""{fed}":{{"spike_train":1,"requester_agent_id":"somebody"}}"#),
        format!(r#""{fed}":{{"cortical_idx":99999}}"#),
        format!(r#""{fed}":7"#),
        r#""refrac":1.5"#.to_string(),
        r#""name":"a","cortical_name":"b""#.to_string(),
    ] {
        record.take(InOrder, "PUT", AREAS, &many(&changes));
        let held = properties(record.address, &fed);
        writeln!(
            record.replies,
            "  {} {}",
            held["neuron_leak_coefficient"], held["neuron_refractory_period"]
        )
        .unwrap();
    }

    // Each other name a parameter is listed under, and one parameter of each kind of area, sent with what it has now
    let mut aliases_sent = Vec::new();
    for (id, name) in [(&fed, "<fed>"), (&memory, "<memory>"), (&sensor, "<sensor>")] {
        let path = format!("/v1/cortical_area/parameter_schema?cortical_id={}", query(id));
        let (status, _, schema) = send(record.address, "GET", &path, "");
        assert_eq!(status, 200, "{schema}");
        let schema: serde_json::Value = serde_json::from_str(&schema).unwrap();
        for (index, parameter) in schema["parameters"].as_array().unwrap().iter().enumerate() {
            let key = parameter["key"].as_str().unwrap();
            let mut named = Vec::new();
            for alias in parameter["aliases"].as_array().unwrap() {
                let alias = alias.as_str().unwrap().to_string();
                if !aliases_sent.contains(&alias) {
                    writeln!(record.replies, "{name} {key} is also {alias}").unwrap();
                    aliases_sent.push(alias.clone());
                    named.push(alias);
                }
            }
            if index == 0 {
                named.push(key.to_string());
            }
            for named in named {
                let body = format!(r#"{{"cortical_id":"{id}","{named}":{}}}"#, parameter["current_value"]);
                record.labelled(&format!("{name} {named} as it is"), AREA, &body);
            }
        }
    }

    // The old names of the region calls
    let region_path = "/v1/region/region";
    let new = |fields: &str| format!(r#"{{"parent_region_id":"{region}",{fields}}}"#);
    for fields in [
        r#""name":"Old","coordinates_2d":[1,2],"coordinates_3d":[3,4,5],"region_type":"undefined""#,
        r#""title":"Old","coordinate_2d":[1,2],"coordinate_3d":[3,4,5],"region_type":"Undefined""#,
        r#""name":"a","title":"b","coordinate_2d":[1,2],"coordinate_3d":[3,4,5]"#,
        r#""name":null,"coordinate_2d":[1,2],"coordinate_3d":[3,4,5]"#,
        r#""title":"Old","coordinates_2d":null,"coordinate_3d":[3,4,5]"#,
    ] {
        let reply = record.take(AnyOrder, "POST", region_path, &new(fields));
        let reply: serde_json::Value = serde_json::from_str(&reply).unwrap_or_default();
        if let Some(id) = reply["region_id"].as_str() {
            record.names.push((id.to_string(), "<made>"));
        }
    }
    let changed = |fields: &str| format!(r#"{{"region_id":"{region}",{fields}}}"#);
    for fields in [
        r#""name":"a""#,
        r#""region_title":"b""#,
        r#""coordinates_2d":[5,6],"coordinates_3d":[7,8,9]"#,
        r#""name":"a","region_title":"b""#,
        r#""name":null,"title":"b""#,
        r#""name":null"#,
        r#""coordinates_2d":null,"colour":null"#,
        r#""name":1"#,
        r#""region_type":"undefined""#,
        r#""name":"c","colour":1"#,
    ] {
        record.take(InOrder, "PUT", region_path, &changed(fields));
    }
    let relocate = "/v1/region/relocate_members";
    for body in [
        format!(r#"{{"{region}":{{"coordinates_2d":[1,1]}}}}"#),
        format!(r#"{{"regions":{{"{region}":{{"coordinates_3d":[1,1,1]}}}}}}"#),
        format!(r#"{{"{region}":{{"coordinates_2d":[1,1],"coordinate_2d":[1,1]}}}}"#),
        format!(r#"{{"{region}":{{"coordinates_2d":null}}}}"#),
        format!(r#"{{"{region}":{{"coordinates_2d":[1,1],"colour":1}}}}"#),
        format!(r#"{{"regions":{{"{region}":{{"coordinate_2d":[1,1]}}}},"other":1}}"#),
    ] {
        record.take(InOrder, "PUT", relocate, &body);
    }
    for body in [r#"{"id":"none"}"#, r#"{"id":"none","region_id":"none"}"#, r#"{"id":null}"#] {
        record.take(InOrder, "DELETE", region_path, body);
        record.take(InOrder, "DELETE", "/v1/region/region_and_members", body);
    }

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
    assert_recorded(
        &record.replies,
        include_str!("old_formats_over_rest/old_edit_keys.txt"),
        "old_edit_keys.txt",
    );
}

/// `value` with every number as a fraction, as the Brain Visualizer writes what it has read when it undoes a deletion
fn as_fractions(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Number(number) => serde_json::json!(number.as_f64().unwrap()),
        Value::Array(items) => Value::Array(items.iter().map(as_fractions).collect()),
        Value::Object(members) => Value::Object(members.iter().map(|(key, value)| (key.clone(), as_fractions(value))).collect()),
        other => other.clone(),
    }
}

/// An area as read, sent back the way an undo does: in fractions, but for the positions
fn as_undone(read: &serde_json::Value) -> serde_json::Value {
    let mut body = as_fractions(read);
    for key in ["coordinates_3d", "coordinates_2d"] {
        body[key] = read[key].clone();
    }
    body
}

/// What the Brain Visualizer sends to undo a deletion (`DeleteAreaEdit.gd`): the area in fractions, without the keys of
/// its `_PUT_SKIP`
fn as_an_undo_sends(read: &serde_json::Value) -> serde_json::Value {
    const PUT_SKIP: [&str; 22] = [
        "properties",
        "cortical_mapping_dst",
        "cortical_id_s",
        "cortical_idx",
        "cortical_name",
        "cortical_dimensions",
        "coordinates_3d",
        "coordinates_2d",
        "cortical_group",
        "cortical_type",
        "area_type",
        "brain_region_id",
        "parent_region_id",
        "cortical_sub_group",
        "group_id",
        "dev_count",
        "device_count",
        "neuron_count",
        "synapse_count",
        "incoming_synapse_count",
        "outgoing_synapse_count",
        "memory_twin_areas",
    ];
    let mut body = as_fractions(read);
    body.as_object_mut()
        .expect("an object")
        .retain(|key, _| !PUT_SKIP.contains(&key.as_str()));
    body
}

/// `value` as another one, of the same kind
fn other_than(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::{json, Value};
    match value {
        Value::Null => json!(1),
        Value::Bool(flag) => json!(!flag),
        Value::Number(number) => json!(number.as_f64().unwrap() as i64 + 1),
        Value::String(text) => json!(format!("{text}x")),
        Value::Array(items) => Value::Array(items.iter().map(other_than).chain([json!(1)]).collect()),
        Value::Object(members) => {
            let mut members = members.clone();
            members.insert("zebra".to_string(), json!(1));
            Value::Object(members)
        }
    }
}

/// The body of an edit of one key
fn only(id: &str, key: &str, value: &serde_json::Value) -> String {
    serde_json::json!({"cortical_id": id, key: value}).to_string()
}

/// The `properties` of an area with its first mapping rule changed, as the body of an edit
fn with_rule(id: &str, properties: &serde_json::Value, key: &str, value: Option<serde_json::Value>) -> String {
    let mut properties = properties.clone();
    let rules = properties["cortical_mapping_dst"].as_object_mut().unwrap().values_mut().next().unwrap();
    let rule = rules[0].as_object_mut().unwrap();
    match value {
        Some(value) => rule.insert(key.to_string(), value),
        None => rule.remove(key),
    };
    only(id, "properties", &properties)
}

#[test]
fn an_area_sent_back_is_answered_as_recorded() {
    use serde_json::{json, Value};
    let (mut brain, mut record, [fed, feeding, memory], _) = started();
    let mapping = |address, source: &str, destination: &str, rule: &str| {
        let body = format!(r#"{{"src_cortical_area":"{source}","dst_cortical_area":"{destination}","mapping_string":[{rule}]}}"#);
        let (status, _, mapped) = send(address, "PUT", "/v1/cortical_mapping/mapping_properties", &body);
        assert_eq!(status, 200, "{mapped}");
    };
    let rule = |multiplier: &str| {
        format!(
            r#"{{"morphology_id":"All to All","morphology_scalar":[1,1,1],"postSynapticCurrent_multiplier":{multiplier},"plasticity_flag":false}}"#
        )
    };
    mapping(record.address, &feeding, &fed, &rule("1"));
    let sensor = sensor(&mut record);
    let power = POWER.to_string();

    // A whole area, of each kind
    for (id, name) in [(&feeding, "<feeding>"), (&memory, "<memory>"), (&sensor, "<sensor>"), (&power, "<power>")] {
        let read = properties(record.address, id);
        record.labelled(&format!("{name} as read"), AREA, &read.to_string());
        record.labelled(&format!("{name} in fractions but the positions"), AREA, &as_undone(&read).to_string());
        record.labelled(&format!("{name} as an undo sends it"), AREA, &as_an_undo_sends(&read).to_string());
    }
    let read = properties(record.address, &feeding);
    record.labelled("<feeding> as read, positions in fractions too", AREA, &as_fractions(&read).to_string());
    let mut with_zebra = read.clone();
    with_zebra["zebra"] = json!(1);
    record.labelled("<feeding> as read and zebra", AREA, &with_zebra.to_string());

    // Each read only key, on the first of these areas that has it
    let areas = [(&sensor, "<sensor>"), (&memory, "<memory>"), (&feeding, "<feeding>"), (&power, "<power>")];
    for key in [
        "cortical_id_s",
        "cortical_idx",
        "area_type",
        "cortical_group",
        "cortical_type",
        "neuron_count",
        "synapse_count",
        "incoming_synapse_count",
        "outgoing_synapse_count",
        "neuron_plasticity_constant",
        "neuron_burst_engine_active",
        "mp_learning_enabled",
        "mp_change_mode",
        "properties",
        "cortical_subtype",
        "encoding_type",
        "encoding_format",
        "unit_id",
        "subunit_id",
        "coding_signage",
        "coding_behavior",
        "coding_type",
        "coding_options",
        "parent_region_id",
        "visualization_voxel_granularity",
    ] {
        let (id, name, now) = areas
            .iter()
            .map(|(id, name)| (*id, *name, properties(record.address, id)[key].clone()))
            .find(|(_, _, now)| !now.is_null())
            .unwrap_or((&feeding, "<feeding>", Value::Null));
        record.labelled(&format!("{name} {key} as read"), AREA, &only(id, key, &now));
        record.labelled(&format!("{name} {key} other"), AREA, &only(id, key, &other_than(&now)));
        record.labelled(&format!("{name} {key} null"), AREA, &only(id, key, &Value::Null));
    }
    let count = properties(record.address, &feeding)["neuron_count"].clone();
    record.labelled(
        "<feeding> neuron_count in fractions",
        AREA,
        &only(&feeding, "neuron_count", &as_fractions(&count)),
    );
    record.labelled(
        "<feeding> area_type of another kind",
        AREA,
        &only(&feeding, "area_type", &json!({"a": 1})),
    );

    // Parameters a memory area doesn't have, and those only it has
    let read = properties(record.address, &memory);
    for key in [
        "firing_threshold_increment_x",
        "firing_threshold_increment_y",
        "firing_threshold_increment_z",
        "neuron_constant_leak",
        "neuron_fire_threshold_increment",
        "neuron_leak_coefficient",
        "neuron_leak_variability",
        "neuron_mp_charge_accumulation",
        "neuron_excitability",
        "neuron_post_synaptic_potential_max",
        "neuron_degeneracy_coefficient",
    ] {
        let now = &read[key];
        if !now.is_null() {
            record.labelled(&format!("<memory> {key} as read"), AREA, &only(&memory, key, now));
        }
        record.labelled(&format!("<memory> {key} other"), AREA, &only(&memory, key, &other_than(now)));
    }
    record.labelled(
        "<memory> rate_modulated_leak",
        AREA,
        &only(&memory, "rate_modulated_leak", &json!({"enabled": false})),
    );
    for (key, value) in [
        ("neuron_init_lifespan", json!(1)),
        ("neuron_lifespan_growth_rate", json!(1)),
        ("neuron_longterm_mem_threshold", json!(1)),
        ("temporal_depth", json!(1)),
        ("memory_neuron_cap", json!(1)),
        ("ltm_eviction", json!("lru")),
    ] {
        record.labelled(&format!("<feeding> {key}"), AREA, &only(&feeding, key, &value));
    }

    // `coding_options` written as a list
    let options = properties(record.address, &sensor)["coding_options"].clone();
    let listed = json!([options["signage_options"], options["behavior_options"], options["coding_type_options"]]);
    record.labelled("<sensor> coding_options as a list", AREA, &only(&sensor, "coding_options", &listed));

    // The `properties` of an area with a mapping, written in other ways
    mapping(record.address, &fed, &feeding, &rule("0.1"));
    let tenth = properties(record.address, &fed)["properties"].clone();
    record.labelled(
        "<fed> properties with a multiplier of 0.1, as read",
        AREA,
        &only(&fed, "properties", &tenth),
    );

    let read = properties(record.address, &feeding)["properties"].clone();
    for (label, key, value) in [
        ("a multiplier as 1", "postSynapticCurrent_multiplier", Some(json!(1))),
        ("a multiplier as 1.0", "postSynapticCurrent_multiplier", Some(json!(1.0))),
        ("another multiplier", "postSynapticCurrent_multiplier", Some(json!(2))),
        ("a scalar in fractions", "morphology_scalar", Some(json!([1.0, 1.0, 1.0]))),
        ("a scalar of 1.5", "morphology_scalar", Some(json!([1.5, 1, 1]))),
        ("another scalar", "morphology_scalar", Some(json!([2.0, 1, 1]))),
        ("a plasticity number as 0.0", "plasticity_constant", Some(json!(0.0))),
        ("no synaptic delay", "synaptic_delay_bursts", None),
        ("rule modulators null", "modulators", Some(Value::Null)),
        ("rule modulators empty", "modulators", Some(json!([]))),
        ("an unknown key in a rule", "zebra", Some(json!(1))),
        ("an unknown null key in a rule", "zebra", Some(Value::Null)),
    ] {
        record.labelled(&format!("<feeding> properties, {label}"), AREA, &with_rule(&feeding, &read, key, value));
    }
    let mut listed = read.clone();
    let rule_listed = &mut listed["cortical_mapping_dst"].as_object_mut().unwrap().values_mut().next().unwrap()[0];
    *rule_listed = json!(["All to All", [1, 1, 1], 1, false, 0, 0, 0, 0]);
    record.labelled("<feeding> properties, a rule as a list", AREA, &only(&feeding, "properties", &listed));
    let twice = only(&feeding, "properties", &read).replace(r#""plasticity_flag":false"#, r#""plasticity_flag":false,"plasticity_flag":false"#);
    record.labelled("<feeding> properties, a rule key twice", AREA, &twice);
    for (label, key, value) in [
        ("an unknown key", "zebra", json!(1)),
        ("modulators null", "modulators", Value::Null),
        ("modulators empty", "modulators", json!([])),
    ] {
        let mut changed = read.clone();
        changed[key] = value;
        record.labelled(&format!("<feeding> properties, {label}"), AREA, &only(&feeding, "properties", &changed));
    }
    let listed = json!([read["cortical_mapping_dst"], null]);
    record.labelled("<feeding> properties as a list", AREA, &only(&feeding, "properties", &listed));

    // A rule whose delay and modulators are not the defaults, so that leaving them out changes them
    let gate = r#"{"type":"synaptic.gate","magnitude_percent":100.0,"effect_duration_bursts":3,"rest_bursts":0,"graded":false,"driver_cortical_id":"X19fcG93ZXI="}"#;
    let (status, _, made) = send(record.address, "POST", "/v1/modulator/modulator?modulator_id=Gate", gate);
    assert_eq!(status, 200, "{made}");
    let slow = rule("1").replace('}', r#","synaptic_delay_bursts":3,"modulators":["Gate"]}"#);
    mapping(record.address, &feeding, &fed, &slow);
    let read = properties(record.address, &feeding)["properties"].clone();
    for (label, key, value) in [
        ("a delay of 3 as 3.0", "synaptic_delay_bursts", Some(json!(3.0))),
        ("a delay of 4.0 where it is 3", "synaptic_delay_bursts", Some(json!(4.0))),
        ("no synaptic delay where it is 3", "synaptic_delay_bursts", None),
        ("rule modulators null where it has one", "modulators", Some(Value::Null)),
    ] {
        record.labelled(&format!("<feeding> properties, {label}"), AREA, &with_rule(&feeding, &read, key, value));
    }

    // Read only keys of several areas, shared and of one, and a key given twice
    let many = |changes: &str| format!(r#"{{"cortical_id_list":["{fed}","{feeding}"],{changes}}}"#);
    for changes in [
        r#""area_type":"Custom","requester_agent_id":"somebody""#.to_string(),
        r#""area_type":"other","zebra":1"#.to_string(),
        r#""area_type":null,"zebra":null"#.to_string(),
        r#""mp_change_mode":{"none":null}"#.to_string(),
        format!(r#""{fed}":{{"cortical_id":"{fed}","area_type":"Custom","zebra":null}}"#),
        format!(r#""{fed}":{{"cortical_id":"{feeding}","area_type":"other","zebra":1}}"#),
    ] {
        record.labelled(&format!("several: {changes}"), AREAS, &many(&changes));
    }
    for (label, keys) in [
        ("area_type twice", r#""area_type":"other","area_type":"Custom""#),
        ("zebra twice", r#""zebra":1,"zebra":null"#),
    ] {
        record.labelled(&format!("<feeding> {label}"), AREA, &format!(r#"{{"cortical_id":"{feeding}",{keys}}}"#));
    }

    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
    assert_recorded(&record.replies, include_str!("old_formats_over_rest/sent_back.txt"), "sent_back.txt");
}
