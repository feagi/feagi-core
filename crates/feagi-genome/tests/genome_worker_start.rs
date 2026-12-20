#![cfg(feature = "std")]

mod common;

use common::{builder_with_stored_mapping, stand_in_connectome, ConnectomeAsked, FIQ, ROOT_NAME};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;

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
    let genome = GenomeBuilder::<FIQ>::init_void(
        GenomeObjectMetadata::new("Custom Genome".to_string(), String::new()),
        TargetFrequency::new_from_frequency(30.0).unwrap(),
        BrainRegionIDBuilder::default(),
    ).export_as_storage_genome_full();

    assert_eq!(region_titles_of_worker_with(GenomeStorageLiteOrFull::Full(genome)), ["Custom Genome"]);
}

/// Only checks that such genomes load, as no request can read the mappings back yet
#[test]
fn worker_starts_with_a_genome_holding_mappings() {
    let lite = builder_with_stored_mapping().0.export_as_storage_genome_lite();
    assert_eq!(region_titles_of_worker_with(GenomeStorageLiteOrFull::Lite(lite)), [ROOT_NAME]);

    let full = builder_with_stored_mapping().0.export_as_storage_genome_full();
    assert_eq!(region_titles_of_worker_with(GenomeStorageLiteOrFull::Full(full)), [ROOT_NAME]);
}

/// Mappings need their areas to exist already, and the connectome must only be resumed at the end as
/// each edit pauses it
#[test]
fn every_area_then_mapping_entry_is_added_to_the_connectome_on_load() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    // The connectome tells areas apart by these when their neurons draw, and has to get the same ones on every load
    let mut draw_keys: Vec<u64> = genome.get_cortical_areas().keys().map(|id| u64::from_le_bytes(id.to_bytes())).collect();
    draw_keys.sort();
    let number_entries: usize = genome.get_mappings_voxel_to_voxel().values().map(|mapping| mapping.get_mappings().len()).sum();
    assert!(number_entries > 0);

    let (connectome_requester, connectome) = stand_in_connectome();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome));
    let (_requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();

    let mut edits: Vec<_> = connectome.join().unwrap().into_iter().filter(|asked| !matches!(asked, ConnectomeAsked::BurstRate(_))).collect();
    edits[..draw_keys.len()].sort_by_key(|asked| match asked {
        ConnectomeAsked::AddCorticalArea { draw_key } => *draw_key,
        _ => panic!("expected every area first, got {asked:?}"),
    });
    let mut expected: Vec<_> = draw_keys.into_iter().map(|draw_key| ConnectomeAsked::AddCorticalArea { draw_key }).collect();
    expected.extend(vec![ConnectomeAsked::AddMappingEntry; number_entries]);
    expected.push(ConnectomeAsked::Resume);
    assert_eq!(edits, expected);
}

/// Regions inside regions: the genome stores them in a hash map, so the order they are added in on
/// start is random, and a region can only be added below one that is already there
#[test]
fn worker_starts_20_times_with_regions_nested_5_deep_and_siblings() {
    for _ in 0..20 {
        let mut builder = GenomeBuilder::<FIQ>::init_void(
            GenomeObjectMetadata::new("Root".to_string(), String::new()),
            TargetFrequency::new_from_frequency(30.0).unwrap(),
            BrainRegionIDBuilder::default(),
        );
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
