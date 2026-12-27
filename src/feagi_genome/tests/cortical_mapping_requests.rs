#![cfg(feature = "std")]

use super::common;

use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use common::{builder_with_stored_mapping, stand_in_connectome, stored_synaptogenesis, FIQ, MULTIPLIER};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;

/// Starts a worker with the given genome, and gives its responses to the given requests
fn responses_of(genome: GenomeStorageLiteOrFull<FIQ>, requests: Vec<CorticalMappingRequests>) -> Vec<CorticalMappingResponses> {
    let builder = GenomeManagerWorkerBuilder::with_genome(genome);
    let (requesters, responders) = builder.spawn_related_channel_pairs();
    let (connectome_requester, _connectome) = stand_in_connectome();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();

    let mut requester: FeagiCategoryRequester<CorticalMappingRequestCategory, FeagiRequestResponseChannelsAllocBackend> = requesters.cortical_mapping;
    let responses = requests.into_iter().map(|request| block_on_thread(requester.make_request(request)).unwrap()).collect();
    block_on_thread(worker.stop()).unwrap();
    responses
}

/// The essentials genome, with the IDs of its two mapped areas that aren't power (source, then
/// destination)
fn essentials() -> (GenomeStorageLiteOrFull<FIQ>, CorticalIdentifierBase64, CorticalIdentifierBase64) {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap())
        .export_as_storage_genome_lite();
    let id = *genome
        .get_mappings_voxel_to_voxel()
        .keys()
        .find(|id| CSTProcessingInterconnect::owns_cortical_identifier(&id.source))
        .unwrap();
    (GenomeStorageLiteOrFull::Lite(genome), id.source.to_base_64(), id.destination.to_base_64())
}

fn read_rules(src_cortical_area: CorticalIdentifierBase64, dst_cortical_area: CorticalIdentifierBase64) -> CorticalMappingRequests {
    CorticalMappingRequests::CreateMappingProperties(CreateMappingPropertiesFeagiRequestMessage { src_cortical_area, dst_cortical_area })
}

#[test]
fn mappings_are_listed() {
    let (genome, source, destination) = essentials();
    let responses = responses_of(genome, vec![CorticalMappingRequests::ReadMappingList(ReadMappingListFeagiRequestMessage {})]);

    let [CorticalMappingResponses::ReadMappingList(Ok(list))] = responses.as_slice() else { panic!("mappings could not be listed") };
    // Along with the one from power
    assert_eq!(list.mappings.len(), 2);
    assert!(list.mappings.contains(&[source, destination]));
    assert!(list.mappings.iter().any(|[_, into]| *into == source));
}

#[test]
fn rules_are_read_in_the_direction_of_the_mapping() {
    let (genome, source, destination) = essentials();
    let responses = responses_of(genome, vec![
        read_rules(source, destination),
        read_rules(destination, source),
        CorticalMappingRequests::ReadMapping(ReadMappingFeagiRequestMessage { src_cortical_area: source, dst_cortical_area: destination }),
    ]);

    let [
        CorticalMappingResponses::CreateMappingProperties(Ok(forward)),
        CorticalMappingResponses::CreateMappingProperties(Ok(backward)),
        CorticalMappingResponses::ReadMapping(Ok(raw)),
    ] = responses.as_slice() else { panic!("rules could not be read") };

    assert_eq!(forward.rules.len(), 1);
    assert_eq!(forward.rules[0].morphology_id, "Example Connectivity Rule");
    assert_eq!(forward.rules[0].post_synaptic_current_multiplier, 1.0);
    assert!(backward.rules.is_empty());
    assert_eq!(raw.connections, [serde_json::to_value(&forward.rules[0]).unwrap()]);
}

#[test]
fn afferents_and_efferents_are_read() {
    let afferents = |cortical_area| CorticalMappingRequests::CreateAfferents(CreateAfferentsFeagiRequestMessage { cortical_area });
    let efferents = |cortical_area| CorticalMappingRequests::CreateEfferents(CreateEfferentsFeagiRequestMessage { cortical_area });

    let (genome, source, destination) = essentials();
    let responses = responses_of(genome, vec![afferents(source), efferents(source), afferents(destination), efferents(destination)]);

    let [
        CorticalMappingResponses::CreateAfferents(Ok(into_source)),
        CorticalMappingResponses::CreateEfferents(Ok(from_source)),
        CorticalMappingResponses::CreateAfferents(Ok(into_destination)),
        CorticalMappingResponses::CreateEfferents(Ok(from_destination)),
    ] = responses.as_slice() else { panic!("afferents and efferents could not be read") };
    // Power, which nothing maps into
    assert_eq!(into_source.cortical_areas.len(), 1);
    assert_ne!(into_source.cortical_areas, [destination]);
    assert_eq!(from_source.cortical_areas, [destination]);
    assert_eq!(into_destination.cortical_areas, [source]);
    assert!(from_destination.cortical_areas.is_empty());
}

#[test]
fn areas_outside_the_genome_are_not_found() {
    let (genome, ..) = essentials();
    let (_, other, _) = essentials(); // IDs are random, so this is of another genome
    let responses = responses_of(genome, vec![
        read_rules(other, other),
        CorticalMappingRequests::CreateAfferents(CreateAfferentsFeagiRequestMessage { cortical_area: other }),
    ]);

    assert!(matches!(responses.as_slice(), [
        CorticalMappingResponses::CreateMappingProperties(Err(CreateMappingPropertiesFeagiRequestMessageError::CorticalAreaNotFound)),
        CorticalMappingResponses::CreateAfferents(Err(CreateAfferentsFeagiRequestMessageError::CorticalAreaNotFound)),
    ]));
}

/// Full genomes hold stored synapses, which the designer holds as generators
#[test]
fn mappings_of_a_full_genome_are_read() {
    let (builder, mapping_id, _) = builder_with_stored_mapping();
    let power = mapping_id.source.to_base_64();
    let responses = responses_of(GenomeStorageLiteOrFull::Full(builder.export_as_storage_genome_full()), vec![read_rules(power, power)]);

    let [CorticalMappingResponses::CreateMappingProperties(Ok(rules))] = responses.as_slice() else { panic!("rules could not be read") };
    assert_eq!(rules.rules.len(), 1);
    assert_eq!(rules.rules[0].morphology_id, "All to All");
}

/// What BV loads every mapping from
#[test]
fn detailed_cortical_map_holds_every_rule_of_each_pair() {
    let (mut builder, mapping_id, _) = builder_with_stored_mapping();
    // A second entry between the same areas
    let synaptogenesis = stored_synaptogenesis();
    builder.add_cortical_mapping_entry_voxel_to_voxel(
        mapping_id.source, mapping_id.destination, ConnectivityRuleIdentifier::AllToAll, synaptogenesis, None, SynapticDelay::new(3).unwrap(),
    ).unwrap();
    let power = mapping_id.source.to_base_64();

    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()));
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (connectome_requester, _connectome) = stand_in_connectome();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();
    let response = block_on_thread(requesters.cortical_area.make_request(
        CorticalAreaRequests::ReadCorticalMapDetailed(ReadCorticalMapDetailedFeagiRequestMessage {})
    )).unwrap();
    block_on_thread(worker.stop()).unwrap();

    let CorticalAreaResponses::ReadCorticalMapDetailed(Ok(response)) = response else { panic!("the map could not be read") };
    // Compared as JSON, as that is the shape BV relies on
    let json = serde_json::to_value(&response).unwrap();
    let rules = json[power.as_str()][power.as_str()].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    for rule in rules {
        assert_eq!(rule["morphology_id"], "All to All");
        assert_eq!(rule["morphology_scalar"], serde_json::json!([1, 1, 1]));
        assert_eq!(rule["postSynapticCurrent_multiplier"], MULTIPLIER);
    }
    let mut delays: Vec<_> = rules.iter().map(|rule| rule["synaptic_delay_bursts"].as_u64().unwrap()).collect();
    delays.sort();
    assert_eq!(delays, [1, 3]);
}
