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
        data_folder: None, built_in_genomes: Default::default(),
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
