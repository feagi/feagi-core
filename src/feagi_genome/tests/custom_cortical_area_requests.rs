#![cfg(feature = "std")]

use super::common;

use common::{stand_in_connectome, ConnectomeAsked, FIQ, VISUALIZATION_BYTES_PER_AREA};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use std::collections::HashMap;

type Requesters = GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>;
type CreateResult = Result<CreateCustomCorticalAreaFeagiRequestMessageResponse, CreateCustomCorticalAreaFeagiRequestMessageError>;

/// Loads the essentials genome, then runs `requests` with the IDs of its root and inner regions.
/// Gives what the connectome was asked to do after the genome was loaded
fn asked_by(requests: impl FnOnce(&mut Requesters, String, String)) -> Vec<ConnectomeAsked> {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    let root = genome.get_root_brain_region_id().to_uuid_string();
    let inner = genome.get_inner_brain_regions().keys().next().unwrap().to_uuid_string();
    let number_asked_on_load = genome.get_cortical_areas().len() + 2 + 2; // Its mapping entries, the burst rate, and resuming

    let (connectome_requester, connectome) = stand_in_connectome();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome));
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    requests(&mut requesters, root, inner);
    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
    connectome.join().unwrap().split_off(number_asked_on_load)
}

fn create(requesters: &mut Requesters, brain_region_id: String, cortical_dimensions: [u32; 3]) -> CreateResult {
    create_at(requesters, brain_region_id, cortical_dimensions, None)
}

fn create_at(requesters: &mut Requesters, brain_region_id: String, cortical_dimensions: [u32; 3], coordinates_2d: Option<[Option<i32>; 2]>) -> CreateResult {
    let request = CorticalAreaRequests::CreateCustomCorticalArea(CreateCustomCorticalAreaFeagiRequestMessage {
        cortical_name: "Custom".to_string(),
        cortical_dimensions,
        coordinates_3d: [4, -5, 6],
        coordinates_2d,
        brain_region_id,
        cortical_sub_group: None,
        sub_group_id: None,
        cortical_group: Some("CUSTOM".to_string()),
        psp_uniform_distribution: None,
        neuron_psp_uniform_distribution: None,
    });
    let CorticalAreaResponses::CreateCustomCorticalArea(result) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
        panic!("wrong response")
    };
    result
}

#[test]
fn custom_area_is_created_in_the_genome_and_the_connectome() {
    let asked = asked_by(|requesters, _, inner| {
        let created = create_at(requesters, inner.clone(), [3, 4, 5], Some([Some(7), Some(-8)])).unwrap();
        assert_eq!(created.cortical_name, "Custom");

        let request = CorticalAreaRequests::ReadCorticalAreaGeometry(ReadCorticalAreaGeometryFeagiRequestMessage {});
        let CorticalAreaResponses::ReadCorticalAreaGeometry(Ok(geometry)) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
            panic!("geometry could not be read")
        };
        // Compared as JSON, as that is what BV reads
        let area = serde_json::to_value(&geometry).unwrap()[created.cortical_id.as_str()].clone();
        assert_eq!(area["cortical_name"], "Custom");
        assert_eq!(area["cortical_dimensions"], serde_json::json!([3, 4, 5]));
        assert_eq!(area["cortical_neuron_per_vox_count"], 1);
        assert_eq!(area["coordinates_3d"], serde_json::json!([4, -5, 6]));
        assert_eq!(area["coordinates_2d"], serde_json::json!([7, -8]));
        assert_eq!(area["cortical_type"], "custom");
        assert_eq!(area["parent_region_id"], inner.as_str());

        let request = RegionRequests::ReadRegion(ReadRegionFeagiRequestMessage { region_id: inner });
        let RegionResponses::ReadRegion(Ok(region)) = block_on_thread(requesters.region.make_request(request)).unwrap() else {
            panic!("region could not be read")
        };
        assert!(region.areas.contains(&created.cortical_id.to_string()));
    });
    assert!(matches!(asked[..], [ConnectomeAsked::AddCorticalArea { .. }, ConnectomeAsked::Resume]), "{asked:?}");
}

#[test]
fn custom_area_keeps_the_sub_group_it_was_created_with() {
    asked_by(|requesters, _, inner| {
        let request = CorticalAreaRequests::CreateCustomCorticalArea(CreateCustomCorticalAreaFeagiRequestMessage {
            cortical_name: "Custom".to_string(),
            cortical_dimensions: [1, 1, 1],
            coordinates_3d: [4, -5, 6],
            coordinates_2d: None,
            brain_region_id: inner,
            cortical_sub_group: Some("eyes".to_string()),
            sub_group_id: None,
            cortical_group: None,
            neuron_psp_uniform_distribution: None,
            psp_uniform_distribution: None,
        });
        let CorticalAreaResponses::CreateCustomCorticalArea(Ok(created)) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
            panic!("not created")
        };
        let request = CorticalAreaRequests::ReadCorticalAreaGeometry(ReadCorticalAreaGeometryFeagiRequestMessage {});
        let CorticalAreaResponses::ReadCorticalAreaGeometry(Ok(geometry)) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
            panic!("geometry could not be read")
        };
        let area = serde_json::to_value(&geometry).unwrap()[created.cortical_id.as_str()].clone();
        assert_eq!((&area["cortical_sub_group"], &area["visible"]), (&serde_json::json!("eyes"), &serde_json::json!(true)));
    });
}

#[test]
fn invalid_custom_areas_change_nothing() {
    let asked = asked_by(|requesters, root, inner| {
        type Error = CreateCustomCorticalAreaFeagiRequestMessageError;
        // No neurons, and more than can be indexed (which also overflows 32 and 64 bits)
        for dimensions in [[0, 1, 1], [1, 0, 1], [1, 1, 0], [65536, 65536, 1], [u32::MAX; 3]] {
            assert!(matches!(create(requesters, inner.clone(), dimensions), Err(Error::InvalidInput)));
        }
        assert!(matches!(create(requesters, root, [1, 1, 1]), Err(Error::RegionNotAllowed)));
        assert!(matches!(create(requesters, "not a region".to_string(), [1, 1, 1]), Err(Error::RegionNotFound)));
        let absent = crate::feagi_genome::basis::brain_region::BrainRegionID::new_now().to_uuid_string();
        assert!(matches!(create(requesters, absent, [1, 1, 1]), Err(Error::RegionNotFound)));

        let request = CorticalAreaRequests::ReadCorticalAreaNameList(ReadCorticalAreaNameListFeagiRequestMessage {});
        let CorticalAreaResponses::ReadCorticalAreaNameList(Ok(names)) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
            panic!("names could not be read")
        };
        assert!(!names.cortical_area_name_list.contains(&"Custom".to_string()));
    });
    assert!(asked.is_empty());
}

/// The change counter, and where the visualization of each area starts by its ID
fn read_visualization_context(requesters: &mut Requesters) -> (usize, HashMap<String, usize>) {
    let request = CorticalAreaRequests::ReadVisualizationContext(ReadVisualizationContextFeagiRequestMessage {});
    let CorticalAreaResponses::ReadVisualizationContext(Ok(context)) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
        panic!("visualization context could not be read")
    };
    let starts = context.read_start_byte_indexes.iter().map(|(id, start)| (id.as_str().to_string(), *start as usize)).collect();
    (context.change_counter as usize, starts)
}

#[test]
fn visualization_context_follows_added_areas() {
    asked_by(|requesters, _, inner| {
        let (number_loaded, before) = read_visualization_context(requesters);
        let mut starts: Vec<usize> = before.values().copied().collect();
        starts.sort();
        // In whichever order they were loaded
        assert_eq!(starts, (0..number_loaded).map(|area| area * VISUALIZATION_BYTES_PER_AREA).collect::<Vec<_>>());

        let created = create(requesters, inner, [3, 4, 5]).unwrap();
        let (change_counter, mut after) = read_visualization_context(requesters);
        assert_eq!(change_counter, number_loaded + 1);
        assert_eq!(after.remove(created.cortical_id.as_str()), Some(number_loaded * VISUALIZATION_BYTES_PER_AREA));
        assert_eq!(after, before);
    });
}
