#![cfg(feature = "std")]

#[allow(dead_code)] // Only a part of it is used here
use super::common;

use common::{stand_in_connectome, FIQ};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use serde_json::{json, Value};

/// Starts a worker with the essentials genome, and gives its responses to the given requests as JSON,
/// as that is what clients rely on
fn responses_to(requests: Vec<MorphologyRequests>) -> Vec<Value> {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome));
    let (requesters, responders) = builder.spawn_related_channel_pairs();
    let (connectome_requester, _connectome) = stand_in_connectome();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();

    let mut requester: FeagiCategoryRequester<MorphologyRequestCategory, FeagiRequestResponseChannelsAllocBackend> = requesters.morphology;
    let responses = requests.into_iter()
        .map(|request| serde_json::to_value(block_on_thread(requester.make_request(request)).unwrap()).unwrap())
        .collect();
    block_on_thread(worker.stop()).unwrap();
    responses
}

fn create(name: &str, morphology_type: &str, morphology_parameters: Value) -> MorphologyRequests {
    MorphologyRequests::CreateMorphology(CreateMorphologyFeagiRequestMessage {
        morphology_name: name.to_string(),
        morphology_type: morphology_type.to_string(),
        morphology_parameters: serde_json::from_value(morphology_parameters).unwrap(),
    })
}

#[test]
fn patterns_are_created_and_read_back_unchanged() {
    let parameters = json!({"patterns": [
        [["*", "?", 0], ["?", "?+1", "0..3"]],
        [["1..98", "*", "*"], ["!", "?-1:?+1", "?-="]],
    ]});
    let responses = responses_to(vec![
        create("my patterns", "patterns", parameters.clone()),
        MorphologyRequests::ReadMorphologies(ReadMorphologiesFeagiRequestMessage {}),
        MorphologyRequests::ReadInfo(ReadInfoFeagiRequestMessage { morphology_id: "my patterns".to_string() }),
        MorphologyRequests::CreateMorphologyProperties(CreateMorphologyPropertiesFeagiRequestMessage { morphology_name: "my patterns".to_string() }),
        MorphologyRequests::ReadListTypes(ReadListTypesFeagiRequestMessage {}),
        MorphologyRequests::ReadMorphologyTypes(ReadMorphologyTypesFeagiRequestMessage {}),
        create("my patterns", "patterns", parameters.clone()),
    ]);

    assert_eq!(responses[0]["status"], "success");
    for read in [&responses[1]["my patterns"], &responses[2], &responses[3]] {
        assert_eq!(read["type"], "patterns");
        assert_eq!(read["parameters"], parameters);
    }
    // The type is named the same wherever it is read
    assert_eq!(responses[4]["types"]["patterns"], json!(["my patterns"]));
    assert!(responses[5]["types"].as_array().unwrap().contains(&json!("patterns")));
    assert_eq!(responses[6], "MorphologyNameTaken");
}

#[test]
fn unreadable_patterns_are_refused_and_named() {
    let pair_with = |element: Value| json!({"patterns": [[["*", "*", "*"], ["?", "?", "?"]], [["*", element, "*"], ["?", "?", "?"]]]});
    let mut requests: Vec<MorphologyRequests> = [json!("1-98"), json!(-3), json!(2147483648u32), json!(1.5)].into_iter()
        .map(|element| create("wrong", "patterns", pair_with(element)))
        .collect();
    requests.push(create("wrong", "patterns", json!({"patterns": [[["*", "*"], ["?", "?", "?"]]]})));
    requests.push(create("wrong", "patterns", json!([[["*", "*", "*"], ["?", "?", "?"]]])));
    requests.push(create("wrong", "patterns", json!({"vectors": [[1, 0, 0]]})));
    requests.push(MorphologyRequests::ReadMorphologyList(ReadMorphologyListFeagiRequestMessage {}));
    let responses = responses_to(requests);

    for (response, reason) in responses.iter().zip(["Unreadable", "Negative", "TooLarge", "Unreadable"]) {
        assert_eq!(*response, json!({"UnreadablePattern": {"pair": 2, "side": "Source", "axis": "Y", "reason": reason}}));
    }
    for response in &responses[4..6] {
        assert_eq!(*response, "PatternsWrongShape");
    }
    assert_eq!(responses[6], "InvalidParameters");
    assert!(!responses[7]["morphology_list"].as_array().unwrap().contains(&json!("wrong")), "a refused rule was stored");
}

/// They share how rules are stored and refused with patterns
#[test]
fn vectors_are_created_and_read_back_unchanged() {
    let parameters = json!({"vectors": [[1, -2, 0], [1, -2, 0]]});
    let responses = responses_to(vec![
        create("my vectors", "vectors", parameters.clone()),
        create("wrong", "vectors", json!({"vectors": [["a", 0, 0]]})),
        create("wrong", "nonsense", json!({})),
        create("wrong", "composite", json!({})),
        MorphologyRequests::ReadInfo(ReadInfoFeagiRequestMessage { morphology_id: "my vectors".to_string() }),
        MorphologyRequests::ReadMorphologies(ReadMorphologiesFeagiRequestMessage {}),
        MorphologyRequests::ReadListTypes(ReadListTypesFeagiRequestMessage {}),
    ]);
    assert_eq!(responses[0]["status"], "success");
    assert_eq!(responses[1], "InvalidParameters");
    assert_eq!(responses[2], "UnknownMorphologyType");
    assert_eq!(responses[3], "NotImplemented");
    // The type is named the same as when creating one
    for read in [&responses[4], &responses[5]["my vectors"]] {
        assert_eq!(read["type"], "vectors");
        assert_eq!(read["parameters"], parameters);
    }
    assert_eq!(responses[6]["types"]["vectors"], json!(["my vectors"]));
}

/// Created with a type of its own, and listed as a function: programs made for the legacy types know that one
#[test]
fn randomizers_are_created_with_or_without_a_seed() {
    let responses = responses_to(vec![
        create("seeded", "randomizer", json!({"seed": u64::MAX})),
        create("seedless", "randomizer", json!({})),
        create("wrong", "randomizer", json!({"seed": -1})),
        create("wrong", "randomizer", json!({"seed": "7"})),
        create("wrong", "randomizer", json!({"sead": 7})),
        MorphologyRequests::ReadMorphologies(ReadMorphologiesFeagiRequestMessage {}),
        MorphologyRequests::ReadMorphologyTypes(ReadMorphologyTypesFeagiRequestMessage {}),
    ]);
    for created in &responses[0..2] {
        assert_eq!(created["status"], "success");
    }
    for refused in &responses[2..5] {
        assert_eq!(refused, "InvalidParameters");
    }
    for name in ["seeded", "seedless"] {
        assert_eq!(responses[5][name]["type"], "functions");
    }
    assert!(responses[5].get("wrong").is_none(), "a refused rule was stored");
    assert!(responses[6]["types"].as_array().unwrap().contains(&json!("randomizer")));
}

#[test]
fn built_in_functions_are_listed_and_cannot_be_replaced() {
    let built_in = ["All to All", "Projector", "Transpose XY", "Transpose YZ", "Transpose XZ", "Last to First", "First to Last", "Sweeper", "Tile", "Rotator Z"];
    let mut requests = vec![MorphologyRequests::ReadMorphologies(ReadMorphologiesFeagiRequestMessage {})];
    requests.extend(built_in.map(|name| create(name, "vectors", json!({"vectors": [[0, 0, 0]]}))));
    requests.push(create("another", "functions", json!({"functions": []})));
    let responses = responses_to(requests);

    for (name, replaced) in built_in.iter().zip(&responses[1..]) {
        assert_eq!(responses[0][name]["type"], "functions", "{name}");
        assert_eq!(replaced, "MorphologyNameTaken", "{name}");
    }
    assert_eq!(responses[1 + built_in.len()], "UnknownMorphologyType");
}

#[test]
fn the_rules_of_memory_areas_are_listed_and_built_in() {
    for name in ["episodic_memory", "associative_memory"] {
        let responses = responses_to(vec![
            MorphologyRequests::ReadMorphologyList(ReadMorphologyListFeagiRequestMessage {}),
            MorphologyRequests::ReadInfo(ReadInfoFeagiRequestMessage { morphology_id: name.to_string() }),
            MorphologyRequests::ReadMorphologies(ReadMorphologiesFeagiRequestMessage {}),
            MorphologyRequests::ReadListTypes(ReadListTypesFeagiRequestMessage {}),
            create(name, "vectors", json!({"vectors": [[1, 0, 0]]})),
        ]);
        assert!(responses[0]["morphology_list"].as_array().unwrap().contains(&json!(name)));
        assert_eq!((&responses[1]["type"], &responses[1]["class"]), (&json!("functions"), &json!("core")));
        assert_eq!(responses[2][name]["type"], "functions");
        assert!(responses[3]["types"]["functions"].as_array().unwrap().contains(&json!(name)));
        assert_eq!(responses[4], "MorphologyNameTaken");
    }
}
