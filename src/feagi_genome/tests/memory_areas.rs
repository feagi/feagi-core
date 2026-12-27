#![cfg(feature = "std")]
//! Memory areas through the genome manager: how a genome holding them is loaded into the connectome, and what is read of them

use super::common;

use common::{stand_in_connectome, ConnectomeAsked, FIQ};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::basis::parallelism::feagi_signal::implementations::std_signal::{FeagiSignalListenerStd, FeagiSignalStdBackend};
use crate::basis::parallelism::feagi_signal::signal_traits::FeagiSignalListener;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use serde_json::Value;

type Requester = FeagiCategoryRequester<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

fn id<CST: CorticalSubType>(number: u8) -> CorticalIdentifier {
    CorticalIdentifier::try_new_id_from_bytes::<CST>([number, 2, 3, 4, 5, number]).unwrap()
}

/// Two sources, one memory area they are both inputs of, and a twin of the first source
fn genome() -> GenomeStorageLite<FIQ> {
    let mut builder = GenomeBuilder::<FIQ>::init_void(
        GenomeObjectMetadata::new("Memory genome".to_string(), String::new()),
        TargetFrequency::new_from_frequency(30.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let interconnect = |builder: &mut GenomeBuilder<FIQ>, name: &str, number: u8| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                GenomeObjectMetadata::new(name.to_string(), String::new()),
                Default::default(),
                region,
                id::<CSTProcessingInterconnect>(number),
                CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis(),
            )
            .unwrap()
    };
    let first = interconnect(&mut builder, "First", 1);
    let second = interconnect(&mut builder, "Second", 2);
    let memory = builder
        .add_cortical_area_with_neurogenesis_and_specific_id(
            GenomeObjectMetadata::new("Memory".to_string(), String::new()),
            Default::default(),
            region,
            id::<CSTProcessingMemory>(3),
            CSTProcessingMemory::new_default_spawning_request_for::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(()).export_internal_neurogenesis(),
        )
        .unwrap();
    builder.add_memory_input_with_new_twin(first, memory, id::<CSTProcessingInterconnect>(4)).unwrap();
    builder.add_memory_input(second, memory, None).unwrap();
    builder.export_as_storage_genome_lite()
}

/// A stop during the load ends the genome manager at once, so a test of what was loaded waits for its end
fn wait_until_loaded(mut changes: FeagiSignalListenerStd<BrainAccess>) {
    let start = std::time::Instant::now();
    while changes.try_take().unwrap() != Some(BrainAccess::Running) {
        assert!(start.elapsed().as_secs() < 30, "the genome was never loaded");
        std::thread::yield_now();
    }
}

#[test]
fn memory_ids_are_not_interconnect_ids() {
    let memory = id::<CSTProcessingMemory>(7);
    let interconnect = id::<CSTProcessingInterconnect>(7);
    assert_ne!(memory, interconnect);
    assert!(CSTProcessingMemory::owns_cortical_identifier(&memory) && !CSTProcessingInterconnect::owns_cortical_identifier(&memory));
    assert!(CSTProcessingInterconnect::owns_cortical_identifier(&interconnect) && !CSTProcessingMemory::owns_cortical_identifier(&interconnect));
    // The second byte of the ID says which, and the bytes read back as what they were
    assert_eq!((memory.to_bytes()[1], interconnect.to_bytes()[1]), (1, 0));
    assert_eq!(CorticalIdentifier::try_from_bytes(memory.to_bytes()).unwrap(), memory);
    assert_eq!(CorticalIdentifier::try_from_bytes(interconnect.to_bytes()).unwrap(), interconnect);
    // An unknown subtype is no ID
    let mut bytes = memory.to_bytes();
    bytes[1] = 3;
    assert!(CorticalIdentifier::try_from_bytes(bytes).is_err());
    // Base 64
    let text = memory.to_base_64();
    assert_eq!(text.as_str().parse::<CorticalIdentifierBase64>().unwrap().to_cortical_identifier(), memory);
    assert_ne!(text.as_str(), interconnect.to_base_64().as_str());
}

/// Every area first, then the memory inputs in the order of their encoded IDs, each followed by its twin
#[test]
fn memory_inputs_are_added_to_the_connectome_after_the_areas_in_the_order_of_their_ids() {
    let genome = genome();
    let mut inputs: Vec<(Vec<u8>, CorticalMappingMemoryInputIdentifier, bool)> = genome
        .get_memory_inputs()
        .iter()
        .map(|(id, input)| (postcard::to_allocvec(id).unwrap(), *id, input.twin.is_some()))
        .collect();
    inputs.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(inputs.len(), 2);
    let mut expected = Vec::new();
    for (_, input, has_twin) in &inputs {
        expected.push(ConnectomeAsked::AddMemoryInput { source_key: u64::from_le_bytes(input.source.to_bytes()) });
        if *has_twin {
            expected.push(ConnectomeAsked::AddMemoryReplay);
        }
    }
    let number_areas = genome.get_cortical_areas().len();
    assert_eq!(number_areas, 4);

    let (connectome_requester, connectome) = stand_in_connectome();
    let (state, changes) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome)).with_state_signal(state);
    let (_requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    wait_until_loaded(changes);
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();

    let edits: Vec<_> = connectome.join().unwrap().into_iter().filter(|asked| !matches!(asked, ConnectomeAsked::BurstRate(_))).collect();
    assert!(edits[..number_areas].iter().all(|asked| matches!(asked, ConnectomeAsked::AddCorticalArea { .. })), "{edits:?}");
    assert_eq!(edits[number_areas..number_areas + expected.len()], expected[..]);
    assert_eq!(edits.len(), number_areas + expected.len() + 1);
    assert_eq!(edits.last(), Some(&ConnectomeAsked::Resume));
}

fn read(requester: &mut Requester, cortical_id: &CorticalIdentifierBase64) -> Value {
    let request = CorticalAreaRequests::CreateCorticalAreaProperties(CreateCorticalAreaPropertiesFeagiRequestMessage { area: CorticalAreaIdOnly { cortical_id: cortical_id.clone() } });
    let CorticalAreaResponses::CreateCorticalAreaProperties(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else {
        panic!("properties could not be read")
    };
    serde_json::to_value(&response).unwrap()
}

#[test]
fn the_properties_of_a_memory_area_are_read_as_those_of_a_memory_area() {
    let genome = genome();
    let memory = id::<CSTProcessingMemory>(3).to_base_64();
    let first = id::<CSTProcessingInterconnect>(1).to_base_64();
    let (connectome_requester, _connectome) = stand_in_connectome();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome));
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();

    let memory_info = read(&mut requesters.cortical_area, &memory);
    let interconnect_info = read(&mut requesters.cortical_area, &first);
    let schema = CorticalAreaRequests::ReadParameterSchema(ReadParameterSchemaFeagiRequestMessage { cortical_id: Some(memory) });
    let CorticalAreaResponses::ReadParameterSchema(Ok(schema)) = block_on_thread(requesters.cortical_area.make_request(schema)).unwrap() else { panic!("no schema") };
    block_on_thread(worker.stop()).unwrap();

    // It has settings of its own and some of those of other areas, and no size to change
    let keys: Vec<&str> = schema.parameters.iter().map(|parameter| parameter.key.as_str()).collect();
    assert_eq!(keys, ["cortical_name", "visible", "cortical_sub_group", "coordinates_3d", "coordinates_2d", "neurons_per_voxel",
        "neuron_init_lifespan", "neuron_lifespan_growth_rate", "neuron_longterm_mem_threshold", "temporal_depth", "memory_neuron_cap", "ltm_eviction",
        "modulators", "neuron_fire_threshold", "neuron_firing_threshold_limit", "neuron_refractory_period", "neuron_consecutive_fire_count", "neuron_snooze_period",
        "neuron_post_synaptic_potential", "neuron_psp_uniform_distribution", "neuron_mp_driven_psp"]);

    assert_eq!(memory_info["area_type"], "Memory");
    assert_eq!(memory_info["cortical_group"], "MEMORY");
    assert_eq!(memory_info["cortical_type"], "memory");
    assert_eq!(memory_info["cortical_dimensions"], serde_json::json!([1, 1, 1]));
    assert_eq!(memory_info["neuron_post_synaptic_potential"], 1.0);
    assert_eq!(memory_info["neuron_psp_uniform_distribution"], false);
    assert_eq!(memory_info["neuron_mp_driven_psp"], false);
    // The recall settings, in the fields of the same meaning
    assert_eq!(memory_info["neuron_fire_threshold"], 1.0);
    assert_eq!(memory_info["neuron_firing_threshold_limit"], 0.0);
    assert_eq!(memory_info["neuron_refractory_period"], 0);
    assert_eq!(memory_info["neuron_consecutive_fire_count"], 0);
    assert_eq!(memory_info["neuron_snooze_period"], 0);
    // The memory settings
    assert_eq!(memory_info["neuron_init_lifespan"], 9);
    assert_eq!(memory_info["neuron_lifespan_growth_rate"], 1.0);
    assert_eq!(memory_info["neuron_longterm_mem_threshold"], 100);
    assert_eq!(memory_info["temporal_depth"], 1);

    // Another kind of area is read as before
    assert_eq!(interconnect_info["area_type"], "Custom");
    assert_eq!(interconnect_info["cortical_group"], "CUSTOM");
    assert_eq!(interconnect_info["cortical_type"], "custom");
    assert_eq!(interconnect_info["neuron_init_lifespan"], 0);
    assert!(interconnect_info["temporal_depth"].is_null());
}
