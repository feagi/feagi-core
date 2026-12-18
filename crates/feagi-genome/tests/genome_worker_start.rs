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

/// The connectome must be resumed only after the last area, as each one pauses it
#[test]
fn every_cortical_area_is_added_to_the_connectome_on_load() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    let number_areas = genome.get_cortical_areas().len();

    let (connectome_requester, connectome) = stand_in_connectome();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome));
    let (_requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();

    let edits: Vec<_> = connectome.join().unwrap().into_iter().filter(|asked| !matches!(asked, ConnectomeAsked::BurstRate(_))).collect();
    let mut expected = vec![ConnectomeAsked::AddCorticalArea; number_areas];
    expected.push(ConnectomeAsked::Resume);
    assert_eq!(edits, expected);
}
