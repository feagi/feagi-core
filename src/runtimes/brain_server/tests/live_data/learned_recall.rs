//! A brain taught three pictures and their answers, saved, gives each answer again in a new process, and none without its links

use super::learned_files::{download, layout, read, send};
use super::manual_stimulation::call;
use super::*;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticDataAxonBundleProperties};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

/// The child process gets the folder with the saved files here
const FILES: &str = "FEAGI_TEST_LEARNED_RECALL";
const TRIALS: usize = 20;
const ROUNDS: usize = 6;
/// Bursts from one stimulus to the next. Longer than the window that learns, so that no picture meets another answer
const APART: u64 = 12;

type Voxel = [u64; 3];

/// Three pictures of a 4 by 4 area, and the voxel of the answer area that goes with each
const PICTURES: [[Voxel; 4]; 3] = [
    [[0, 0, 0], [1, 1, 0], [2, 2, 0], [3, 3, 0]],
    [[3, 0, 0], [2, 1, 0], [1, 2, 0], [0, 3, 0]],
    [[0, 0, 0], [1, 0, 0], [2, 0, 0], [3, 0, 0]],
];
const ANSWERS: [Voxel; 3] = [[0, 0, 0], [1, 0, 0], [2, 0, 0]];

/// The IDs of the picture, answer and memory areas
struct Areas {
    picture: String,
    answer: String,
    memory: String,
}

/// A picture area that a memory area reads, and an answer area to which the memory area learns links. Nothing is connected
fn blank_genome() -> (GenomeStorageLiteOrFull<Fiq>, Areas) {
    let mut builder = GenomeBuilder::<Fiq>::init_void(GenomeObjectMetadata::new("Answers".to_string(), String::new()), TargetFrequency::new_from_frequency(200.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let named = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let region = builder.add_brain_region(named("Inner"), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let area = |builder: &mut GenomeBuilder<Fiq>, name: &str, dimensions: [usize; 3]| {
        let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<Fiq, <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<Fiq>>();
        generator.neuron_layout = layout(dimensions);
        let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
        builder
            .add_cortical_area_with_spawning_request(named(name), Default::default(), region, CSTProcessingInterconnect::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(neurogenesis, ()))
            .unwrap()
    };
    let picture = area(&mut builder, "Picture", [4, 4, 1]);
    let answer = area(&mut builder, "Answer", [3, 1, 1]);
    // As the default memory area, but a memory is soon kept for good
    let mut generator = <NMFeagiLegacyMemoryQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingMemory>>::spawn_neurogenesis_generator::<Fiq, <CSTProcessingMemory as CorticalSubType>::NeuronLayoutDefault<Fiq>>();
    generator.cortical_properties.initial_lifespan = wrapped::Period::new(200.0);
    generator.cortical_properties.longterm_threshold = wrapped::Period::new(1.0);
    let neurogenesis = <NMFeagiLegacyMemoryQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingMemory>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
    let memory = builder
        .add_cortical_area_with_spawning_request(named("Memory"), Default::default(), region, CSTProcessingMemory::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(neurogenesis, ()))
        .unwrap();
    builder.add_memory_input(picture, memory, None).unwrap();
    let properties = SMV2VPlasticDataAxonBundleProperties {
        start_weight: 1.0,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(3).unwrap(),
            constant: 1,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: true,
        },
    };
    builder.add_learned_mapping(memory, answer, properties, SynapticDelay::SHORTEST, None).unwrap();
    let [picture, answer, memory] = [picture, answer, memory].map(|id| id.to_base_64().to_string());
    (GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()), Areas { picture, answer, memory })
}

fn encoded(id: &str) -> String {
    id.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D")
}

fn history(rest: SocketAddr, areas: &Areas, since: Option<u64>) -> Value {
    let since = since.map_or(String::new(), |since| format!("&since={since}"));
    let path = format!("/v1/burst_engine/fire_history?areas={}&bursts=100{since}", encoded(&areas.answer));
    let (status, reply) = send(rest, "GET", &path, b"");
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
    serde_json::from_slice(&reply).unwrap()
}

fn current_burst(rest: SocketAddr, areas: &Areas) -> u64 {
    history(rest, areas, None)["current_burst"].as_u64().unwrap()
}

/// Stimulates these voxels of these areas through the web call, and gives what fired in the answer area after it
fn stimulate(rest: SocketAddr, areas: &Areas, payload: Value) -> BTreeSet<[u64; 3]> {
    let before = current_burst(rest, areas);
    let (status, reply) = call(rest, "/v1/agent/manual_stimulation", &json!({"stimulation_payload": payload}));
    assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
    let start = Instant::now();
    while current_burst(rest, areas) < before + APART {
        assert!(start.elapsed() < LIMIT, "the bursts do not go on");
        std::thread::sleep(Duration::from_millis(2));
    }
    let reply = history(rest, areas, Some(before));
    assert_eq!(reply["truncated"], json!(false), "{reply}");
    let frames = reply["areas"][&areas.answer]["frames"].as_array().unwrap();
    let voxels = frames.iter().flat_map(|frame| frame["voxels"].as_array().unwrap());
    voxels.map(|voxel| [0, 1, 2].map(|axis| voxel[axis].as_f64().unwrap() as u64)).collect()
}

/// How many memories the memory area lists as kept for good
fn memories(rest: SocketAddr, areas: &Areas) -> u64 {
    let (status, reply) = send(rest, "GET", &format!("/v1/cortical_area/memory?cortical_id={}", encoded(&areas.memory)), b"");
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
    serde_json::from_slice::<Value>(&reply).unwrap()["long_term_neuron_count"].as_u64().unwrap()
}

/// Teaches the pairs, then saves the Genome+ and the connectome of a brain that learns no more
fn taught_files() -> ([Vec<u8>; 2], Areas) {
    let (zenoh, rest) = (free_address(), free_address());
    let (genome, areas) = blank_genome();
    let brain = start_brain_with_genome(zenoh, rest, genome);
    // The record of what fires starts with the first request
    current_burst(rest, &areas);
    for _ in 0..ROUNDS {
        for (picture, answer) in PICTURES.iter().zip(ANSWERS) {
            stimulate(rest, &areas, json!({&areas.picture: picture, &areas.answer: [answer]}));
        }
    }
    for (path, body) in [
        ("/v1/cortical_area/learning_frozen", json!({"cortical_area": areas.memory, "frozen": true})),
        ("/v1/cortical_mapping/plasticity_frozen", json!({"src_cortical_area": areas.memory, "dst_cortical_area": areas.answer, "frozen": true})),
    ] {
        let (status, reply) = send(rest, "PUT", path, body.to_string().as_bytes());
        assert_eq!(status, 200, "{path}: {}", String::from_utf8_lossy(&reply));
    }
    let files = ["genome_plus", "connectome"].map(|form| download(rest, form));
    // The genome of the same brain holds nothing that was learned
    let (status, genome) = send(rest, "GET", "/v1/genome/download", b"");
    assert_eq!(status, 200);
    assert!(matches!(GenomeStorageLiteOrFull::<Fiq>::from_any_file_bytes(&genome), Ok(GenomeStorageLiteOrFull::Lite(_))), "learned data in a genome");
    stop_brain(brain);
    (files, areas)
}

/// Loads the file into a brain, then shows it each picture alone. Gives how often exactly its answer fired, how often anything
/// did, and the links the loaded brain saves
fn recall(file: &[u8], areas: &Areas) -> (usize, usize, Vec<(u32, u32, u32, Option<u32>, String)>) {
    let (zenoh, rest) = (free_address(), free_address());
    let brain = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), false);
    let (status, reply) = send(rest, "POST", "/v1/genome/upload", file);
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
    let start = Instant::now();
    loop {
        let held = history(rest, areas, None);
        if held["areas"][&areas.answer]["frames"].is_array() {
            break;
        }
        assert!(start.elapsed() < LIMIT, "the loaded brain has no answer area: {held}");
    }
    let (mut right, mut any) = (0, 0);
    for _ in 0..TRIALS {
        for (picture, expected) in PICTURES.iter().zip(ANSWERS) {
            let answered = stimulate(rest, areas, json!({&areas.picture: picture}));
            any += usize::from(!answered.is_empty());
            right += usize::from(answered == BTreeSet::from([expected]));
        }
    }
    // The memories are there with and without links, so silence is for want of links
    assert_eq!(memories(rest, areas), 3);
    let links = read(&download(rest, "genome_plus")).link_list();
    stop_brain(brain);
    (right, any, links)
}

#[test]
fn recall_in_a_new_process() {
    let Ok(folder) = std::env::var(FILES) else { return };
    let ids = std::fs::read_to_string(Path::new(&folder).join("areas")).unwrap();
    let mut ids = ids.lines().map(str::to_string);
    let areas = Areas { picture: ids.next().unwrap(), answer: ids.next().unwrap(), memory: ids.next().unwrap() };
    for form in ["genome_plus", "connectome"] {
        let file = std::fs::read(Path::new(&folder).join(form)).unwrap();
        let saved = std::fs::read(Path::new(&folder).join("genome_plus")).unwrap();
        let saved = read(&saved).link_list();
        // Each of the three memories to its own answer, and nothing else
        let ends: BTreeSet<(u32, u32)> = saved.iter().map(|link| (link.0, link.2)).collect();
        let sources: BTreeSet<u32> = saved.iter().map(|link| link.0).collect();
        assert_eq!((saved.len(), ends.len(), sources.len()), (3, 3, 3), "{saved:?}");
        let (right, any, links) = recall(&file, &areas);
        println!("{form}: {} links, right {right} of {}, answered {any}", links.len(), 3 * TRIALS);
        assert_eq!(links, saved, "{form}: link count, ends or weights");
        assert_eq!((right, any), (3 * TRIALS, 3 * TRIALS), "{form}");
        let (right, any, links) = recall(&read(&file).file_without_links(form == "connectome"), &areas);
        println!("{form} without links: {} links, right {right} of {}, answered {any}", links.len(), 3 * TRIALS);
        assert_eq!((right, any, links.len()), (0, 0, 0), "{form} without links");
    }
}

#[test]
fn a_brain_taught_three_pairs_gives_each_answer_in_a_new_process() {
    let ([genome_plus, connectome], areas) = taught_files();
    let folder = std::env::temp_dir().join(format!("feagi-learned-recall-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("genome_plus"), genome_plus).unwrap();
    std::fs::write(folder.join("connectome"), connectome).unwrap();
    std::fs::write(folder.join("areas"), [areas.picture, areas.answer, areas.memory].join("\n")).unwrap();
    let output = child_test(module_path!(), "recall_in_a_new_process").arg("--nocapture").env(FILES, &folder).output().expect("the new process");
    std::fs::remove_dir_all(&folder).unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    println!("{printed}");
    assert!(output.status.success(), "{printed}\n{}", String::from_utf8_lossy(&output.stderr));
}
