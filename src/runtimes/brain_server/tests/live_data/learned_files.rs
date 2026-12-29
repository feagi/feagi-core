//! A brain with what it learned, loaded while a program is connected, holds what the file holds

use super::manual_stimulation::call;
use super::*;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::BrainRegionIDBuilder;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::plastic_generator_parameters;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDataAxonBundleProperties;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::PlasticityRuleSettings;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::OneSidedFiring;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::PlasticityWindow;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::CorticalSubTypeLayoutDefault;
use crate::feagi_genome::data::genomes::storage::GenomeStorageFull;
use std::io::{Read, Write};
use std::net::TcpStream;

/// Sends these bytes as the body. Gives the status and the body of the reply
pub(super) fn send(address: SocketAddr, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: {content}\r\nContent-Length: {}\r\n\r\n",
        body.len(),
        content = if method == "PUT" { "application/json" } else { "application/octet-stream" },
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let end = response.windows(4).position(|part| part == b"\r\n\r\n").expect("a head");
    let status = std::str::from_utf8(&response[9..12]).unwrap().parse().unwrap();
    (status, response.split_off(end + 4))
}

pub(super) fn layout(dimensions: [usize; 3]) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([dimensions[0], dimensions[1], dimensions[2], 1]))
}

/// Power drives a source of a memory area, both ends of a connection that learns, and B, to which the memory area learns links
fn learning_genome() -> (GenomeStorageLiteOrFull<Fiq>, [String; 3]) {
    let mut builder = GenomeBuilder::<Fiq>::init_void(GenomeObjectMetadata::new("Learns".to_string(), String::new()), TargetFrequency::new_from_frequency(200.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let named = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let region = builder.add_brain_region(named("Inner"), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let power = builder
        .add_cortical_area_with_spawning_request(named("Power"), Default::default(), root, CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(()))
        .unwrap();
    let area = |builder: &mut GenomeBuilder<Fiq>, name: &str, dimensions: [usize; 3]| {
        let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<Fiq, <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<Fiq>>();
        generator.neuron_layout = layout(dimensions);
        let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
        builder
            .add_cortical_area_with_spawning_request(named(name), Default::default(), region, CSTProcessingInterconnect::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(neurogenesis, ()))
            .unwrap()
    };
    let b = area(&mut builder, "B", [3, 1, 2]);
    let d = area(&mut builder, "D", [1, 1, 4]);
    let e = area(&mut builder, "E", [2, 3, 1]);
    let s = area(&mut builder, "S", [2, 1, 2]);
    let memory = builder
        .add_cortical_area_with_spawning_request(named("Memory"), Default::default(), region, CSTProcessingMemory::new_default_spawning_request_for::<Fiq, NMFeagiLegacyMemoryQuantStandard32Bit>(()))
        .unwrap();
    // Power is outside of Inner, so what it connects to is a port of it
    builder.set_region_ports(region, RegionPorts::new(vec![b, d, e, s], Vec::new(), Vec::new())).unwrap();
    builder.add_memory_input(s, memory, None).unwrap();
    let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<Fiq>::default_neuron_layout();
    for (to, dimensions) in [(b, [3, 1, 2]), (d, [1, 1, 4]), (e, [2, 3, 1]), (s, [2, 1, 2])] {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(power_layout.clone(), layout(dimensions), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(power, to, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
            .unwrap();
    }
    let plastic = |is_associative| SMV2VPlasticDataAxonBundleProperties {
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
            is_associative,
        },
    };
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, 4]), layout([2, 3, 1]), ()).unwrap().into_enum();
    let generator = VoxelToVoxelSynaptogenesisGenerator::new(mapper, plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(plastic(false)).unwrap());
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(d, e, ConnectivityRuleIdentifier::AllToAll, SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
        .unwrap();
    builder.add_learned_mapping(memory, b, plastic(true), SynapticDelay::SHORTEST, None).unwrap();
    let ids = [d, e, memory].map(|id| id.to_base_64().to_string());
    (GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()), ids)
}

/// A Genome+ file as read
pub(super) fn read(genome_plus: &[u8]) -> GenomeStorageFull<Fiq> {
    let GenomeStorageLiteOrFull::Full(held) = GenomeStorageLiteOrFull::<Fiq>::from_any_file_bytes(genome_plus).unwrap() else {
        panic!("no learned data")
    };
    held
}

/// The changed weights, the stored memories and the learned links of a Genome+ file
fn learned(genome_plus: &[u8]) -> [Option<String>; 3] {
    let held = read(genome_plus);
    [held.learned_weights(), held.stored_memories(), held.learned_links()]
}

/// Lets a brain learn, then saves both forms of the same moment: Genome+ first, then the connectome
fn learned_files() -> [Vec<u8>; 2] {
    let (zenoh, rest) = (free_address(), free_address());
    let (genome, [d, e, memory]) = learning_genome();
    let brain = start_brain_that(zenoh, rest, genome, true);
    let mut agent = new_agent(zenoh, "body");
    let start = Instant::now();
    // Memories live a few bursts, so the brain is held after a different number of them each time until one with links is held
    for round in 0.. {
        for _ in 0..200 + round % 17 {
            next_burst(&mut agent);
        }
        assert_eq!(call(rest, "/v1/burst_engine/hold", &serde_json::Value::Null).0, 200);
        if learned(&download(rest, "genome_plus")).iter().all(Option::is_some) {
            break;
        }
        assert!(start.elapsed() < LIMIT, "the brain learns no weight, stores no memory or learns no link");
        assert_eq!(call(rest, "/v1/burst_engine/resume", &serde_json::Value::Null).0, 200);
    }
    // A loaded brain bursts at once. Both switches are saved with it, so that it learns nothing on top of what is compared
    for (path, body) in [
        ("/v1/cortical_area/learning_frozen", serde_json::json!({"cortical_area": memory, "frozen": true})),
        ("/v1/cortical_mapping/plasticity_frozen", serde_json::json!({"src_cortical_area": d, "dst_cortical_area": e, "frozen": true})),
    ] {
        let (status, reply) = send(rest, "PUT", path, body.to_string().as_bytes());
        assert_eq!(status, 200, "{path}: {}", String::from_utf8_lossy(&reply));
    }
    let files = ["genome_plus", "connectome"].map(|form| download(rest, form));
    assert!(learned(&files[0]).iter().all(Option::is_some), "the links ended before the save");
    drop(agent);
    stop_brain(brain);
    files
}

pub(super) fn download(rest: SocketAddr, form: &str) -> Vec<u8> {
    let (status, file) = send(rest, "GET", &format!("/v1/genome/download_{form}"), b"");
    assert_eq!(status, 200, "{form}: {}", String::from_utf8_lossy(&file));
    file
}

#[test]
fn what_was_learned_comes_back_over_rest_with_a_program_connected() {
    let [genome_plus, connectome] = learned_files();
    for (form, file) in [("genome_plus", &genome_plus), ("connectome", &connectome)] {
        let (zenoh, rest) = (free_address(), free_address());
        let brain = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
        let mut agent = new_agent(zenoh, "body");
        next_burst(&mut agent);
        // A damaged file is refused while it is read, and the running brain goes on as it was
        let design = |rest| send(rest, "GET", "/v1/genome/download", b"");
        let before = design(rest);
        assert_eq!(before.0, 200);
        for (number, hostile) in GenomeStorageFull::<Fiq>::hostile_link_files(|| read(&genome_plus)).iter().enumerate() {
            let (status, reply) = send(rest, "POST", "/v1/genome/upload", hostile);
            let reply = String::from_utf8_lossy(&reply);
            assert!(status >= 400 && reply.contains("damaged"), "file {number}: {status} {reply}");
        }
        assert!(matches!(agent.next_event(LIMIT), AgentEvent::Burst(_)), "{form}: the program lost the brain");
        assert_eq!(design(rest), before, "{form}: the running brain changed");
        let (status, reply) = send(rest, "POST", "/v1/genome/upload", file);
        assert_eq!(status, 200, "{form}: {}", String::from_utf8_lossy(&reply));
        // The Genome+ form holds what was learned and no charges
        let reply: serde_json::Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(reply["left_out"]["run_state"].as_bool().unwrap_or(false), form == "connectome", "{form}: {reply}");
        assert!(!reply["left_out"]["learned_links"].as_bool().unwrap_or(false), "{form}: {reply}");
        // The connected program learns that the areas changed, connects again and goes on with the loaded brain
        let start = Instant::now();
        let mut connected_again = false;
        loop {
            match agent.next_event(LIMIT) {
                AgentEvent::Connected { .. } => connected_again = true,
                AgentEvent::Burst(_) if connected_again => break,
                other => assert!(start.elapsed() < LIMIT, "{form}: the program does not go on: {other:?}"),
            }
        }
        let [weights, memories, links] = learned(&download(rest, "genome_plus"));
        let [weights_saved, memories_saved, links_saved] = learned(&genome_plus);
        assert_eq!(weights, weights_saved, "{form}: weights or traces changed on the way");
        assert_eq!(memories, memories_saved, "{form}: memories changed on the way");
        assert_eq!(links, links_saved, "{form}: links changed on the way");
        drop(agent);
        stop_brain(brain);
    }
}
