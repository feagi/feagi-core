#![cfg(feature = "std")]

use super::common;

use common::{builder_with_stored_mapping, stand_in_connectome, ConnectomeAsked, FIQ, ROOT_NAME};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::basis::parallelism::feagi_signal::implementations::std_signal::{FeagiSignalListenerStd, FeagiSignalStdBackend};
use crate::basis::parallelism::feagi_signal::signal_traits::FeagiSignalListener;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_genome::genome_worker::genome_server::genome_copy::create_genome_copy_channels;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeFileError;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::{GenomeManagerWorkerBuilder, GenomeManagerWorkerBuilderError};

/// A genome with nothing but the root region
fn void_builder(root_name: &str) -> GenomeBuilder<FIQ> {
    GenomeBuilder::init_void(
        GenomeObjectMetadata::new(root_name.to_string(), String::new()),
        TargetFrequency::new_from_frequency(30.0).unwrap(),
        BrainRegionIDBuilder::default(),
    )
}

/// A genome needs at least one area to start
fn add_power(builder: &mut GenomeBuilder<FIQ>) {
    let root = *builder.get_root_region_id();
    let power = CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(());
    builder.add_cortical_area_with_spawning_request(GenomeObjectMetadata::new("Power".to_string(), String::new()), Default::default(), root, power).unwrap();
}

/// Starts a worker with the given genome, and reads the titles of its regions
fn region_titles_of_worker_with(genome: GenomeStorageLiteOrFull<FIQ>) -> Vec<String> {
    let builder = GenomeManagerWorkerBuilder::with_genome(genome);
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (connectome_requester, _connectome) = stand_in_connectome();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();

    let response = block_on_thread(requesters.region.make_request(
        RegionRequests::ReadRegionTitles(ReadRegionTitlesFeagiRequestMessage {})
    )).unwrap();
    block_on_thread(worker.stop()).unwrap();

    let RegionResponses::ReadRegionTitles(Ok(response)) = response else { panic!("titles could not be read") };
    response.titles.into_values().collect()
}

#[test]
fn worker_starts_with_the_given_genome() {
    let mut builder = void_builder("Custom Genome");
    add_power(&mut builder);
    let genome = builder.export_as_storage_genome_full();

    assert_eq!(region_titles_of_worker_with(GenomeStorageLiteOrFull::Full(genome)), ["Custom Genome"]);
}

#[test]
fn worker_refuses_a_genome_without_cortical_areas() {
    let mut builder = void_builder("Void");
    let root = *builder.get_root_region_id();
    builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();

    for genome in [
        GenomeStorageLiteOrFull::Lite(void_builder("Void").export_as_storage_genome_lite()),
        GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()),
        GenomeStorageLiteOrFull::Full(void_builder("Void").export_as_storage_genome_full()),
    ] {
        let builder = GenomeManagerWorkerBuilder::with_genome(genome);
        let (_requesters, responders) = builder.spawn_related_channel_pairs();
        let (connectome_requester, connectome) = stand_in_connectome();
        let result = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester));
        assert!(matches!(result, Err(WorkerStartError::WorkerError(GenomeManagerWorkerBuilderError::GenomeWithoutCorticalAreas))));
        assert!(connectome.join().unwrap().is_empty(), "the connectome was asked for something");
    }
}

/// Only checks that such genomes load, as no request can read the mappings back yet
#[test]
fn worker_starts_with_a_genome_holding_mappings() {
    let lite = builder_with_stored_mapping().0.export_as_storage_genome_lite();
    assert_eq!(region_titles_of_worker_with(GenomeStorageLiteOrFull::Lite(lite)), [ROOT_NAME]);

    let full = builder_with_stored_mapping().0.export_as_storage_genome_full();
    assert_eq!(region_titles_of_worker_with(GenomeStorageLiteOrFull::Full(full)), [ROOT_NAME]);
}

/// A stop during the load ends the genome manager at once, so a test of what was loaded waits for its end
fn wait_until_loaded(mut changes: FeagiSignalListenerStd<BrainAccess>) {
    let start = std::time::Instant::now();
    while changes.try_take().unwrap() != Some(BrainAccess::Running) {
        assert!(start.elapsed().as_secs() < 30, "the genome was never loaded");
        std::thread::yield_now();
    }
}

/// What a connectome is asked to do when a worker starts with the given genome, apart from its rate
fn edits_on_start(genome: GenomeStorageLite<FIQ>) -> Vec<ConnectomeAsked> {
    let (connectome_requester, connectome) = stand_in_connectome();
    let (state, changes) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome)).with_state_signal(state);
    let (_requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    wait_until_loaded(changes);
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
    connectome.join().unwrap().into_iter().filter(|asked| !matches!(asked, ConnectomeAsked::BurstRate(_))).collect()
}

/// Mappings need their areas to exist already, and the connectome must only be resumed at the end as
/// each edit pauses it
#[test]
fn every_area_then_mapping_entry_is_added_to_the_connectome_on_load() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    let number_areas = genome.get_cortical_areas().len();
    let number_entries: usize = genome.get_mappings_voxel_to_voxel().values().map(|mapping| mapping.get_mappings().len()).sum();
    assert!(number_entries > 0);

    let edits = edits_on_start(genome);
    let (areas, others) = edits.split_at(number_areas);
    assert!(areas.iter().all(|asked| matches!(asked, ConnectomeAsked::AddCorticalArea { .. })), "expected every area first, got {edits:?}");
    let mut expected = vec![ConnectomeAsked::AddMappingEntry; number_entries];
    expected.push(ConnectomeAsked::Resume);
    assert_eq!(others, expected);
}

/// Which neurons fire by chance depends on their number in the connectome, so areas have to be added in the same
/// order at every start. The genome holds them in a hash map
#[test]
fn areas_are_added_to_the_connectome_in_the_order_of_their_ids() {
    let mut builder = void_builder("Root");
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    // The neuron models tell the areas apart. Their IDs are made up by chance, so this is hardly ever their order
    let mut added = Vec::new();
    for model in [0, 1, 2].repeat(8) {
        let request = match model {
            0 => CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(()),
            1 => CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiSimpleQuantStandard32Bit>(()),
            _ => CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiAdvancedQuantStandard32Bit>(()),
        };
        let metadata = GenomeObjectMetadata::new(format!("Area {}", added.len()), String::new());
        let id = builder.add_cortical_area_with_spawning_request(metadata, Default::default(), region, request).unwrap();
        added.push((id.to_bytes(), model));
    }
    added.sort();
    let expected: Vec<i32> = added.into_iter().map(|(_, model)| model).collect();

    let models: Vec<i32> = edits_on_start(builder.export_as_storage_genome_lite())
        .into_iter()
        .filter_map(|asked| match asked {
            ConnectomeAsked::AddCorticalArea { neuron_model: NMKind::FeagiLegacy(_) } => Some(0),
            ConnectomeAsked::AddCorticalArea { neuron_model: NMKind::FeagiSimple(_) } => Some(1),
            ConnectomeAsked::AddCorticalArea { .. } => Some(2),
            _ => None,
        })
        .collect();
    assert_eq!(models, expected);
}

/// Regions inside regions: the genome stores them in a hash map, so the order they are added in on
/// start is random, and a region can only be added below one that is already there
#[test]
fn worker_starts_20_times_with_regions_nested_5_deep_and_siblings() {
    for _ in 0..20 {
        let mut builder = void_builder("Root");
        add_power(&mut builder);
        let mut titles = vec!["Root".to_string()];
        let mut add = |builder: &mut GenomeBuilder<FIQ>, title: String, parent| {
            titles.push(title.clone());
            builder.add_brain_region(GenomeObjectMetadata::new(title, String::new()), Default::default(), parent, BrainRegionIDBuilder::default()).unwrap()
        };
        let mut parent = *builder.get_root_region_id();
        for depth in 1..=6 {
            // Two siblings at each depth, one of them holds the next level
            add(&mut builder, format!("Sibling {depth}"), parent);
            parent = add(&mut builder, format!("Level {depth}"), parent);
        }

        let mut started = region_titles_of_worker_with(GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()));
        started.sort();
        titles.sort();
        assert_eq!(started, titles);
    }
}

/// The REST server refuses most of these, but a request can reach the manager just after a change. It has to answer
#[test]
fn requests_without_a_brain_are_answered() {
    let mut builder = void_builder("Root");
    add_power(&mut builder);
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    // A connectome that is gone, so the load fails
    let (connectome_requester, connectome) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
    drop(connectome);

    let (state, mut changes) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
    let (mut copies, copy_responder) = create_genome_copy_channels::<FIQ>();
    let builder = GenomeManagerWorkerBuilder::with_genome(genome).with_state_signal(state).with_genome_copies(copy_responder);
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let start = std::time::Instant::now();
    while changes.try_take().unwrap() != Some(BrainAccess::NoBrain) {
        assert!(start.elapsed().as_secs() < 30, "the load was never given up");
        std::thread::yield_now();
    }

    let name = block_on_thread(requesters.genome.make_request(GenomeRequests::ReadName(ReadNameFeagiRequestMessage {}))).unwrap();
    assert!(matches!(name, GenomeResponses::ReadName(Err(_))), "expected a refusal");
    let mut has_no_brain = false;
    block_on_thread(copies.make_request_in_place(|_| {}, |copy| has_no_brain = matches!(copy.genome, Err(GenomeFileError::NoGenome)))).unwrap();
    assert!(has_no_brain);

    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
}
