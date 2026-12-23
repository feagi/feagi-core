#![cfg(feature = "std")]

mod common;

use common::{stand_in_connectome, ConnectomeAsked, FIQ};
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use serde_json::{json, Value};

type Requester = FeagiCategoryRequester<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

/// Loads the essentials genome, then runs `requests` with the IDs of Marco and Power.
/// Marco and Polo are Feagi Legacy areas, Power is not.
/// Gives what the connectome was asked to do after the genome was loaded
fn asked_by(requests: impl FnOnce(&mut Requester, CorticalIdentifierBase64, CorticalIdentifierBase64)) -> Vec<ConnectomeAsked> {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    let number_asked_on_load = genome.get_cortical_areas().len() + 2 + 2; // Its mapping entries, the burst rate, and resuming

    let (connectome_requester, connectome) = stand_in_connectome();
    let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(genome));
    let (mut requesters, responders) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, connectome_requester)).unwrap();

    let request = CorticalAreaRequests::ReadCorticalIdNameMapping(ReadCorticalIdNameMappingFeagiRequestMessage {});
    let CorticalAreaResponses::ReadCorticalIdNameMapping(Ok(names)) = block_on_thread(requesters.cortical_area.make_request(request)).unwrap() else {
        panic!("names could not be read")
    };
    let id_of = |name: &str| names.mapping.iter().find(|(_, n)| *n == name).unwrap().0.clone();
    requests(&mut requesters.cortical_area, id_of("Marco"), id_of("Power"));

    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
    connectome.join().unwrap().split_off(number_asked_on_load)
}

/// The properties as JSON, as that is what BV reads
fn read(requester: &mut Requester, cortical_id: &CorticalIdentifierBase64) -> Value {
    let request = CorticalAreaRequests::CreateCorticalAreaProperties(CreateCorticalAreaPropertiesFeagiRequestMessage { area: CorticalAreaIdOnly { cortical_id: cortical_id.clone() } });
    let CorticalAreaResponses::CreateCorticalAreaProperties(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else {
        panic!("properties could not be read")
    };
    serde_json::to_value(&response).unwrap()
}

/// Edits with the changes in `body`, by the keys BV sends. The ID is given separately as that of
/// power can't be parsed from text yet
fn edit(requester: &mut Requester, cortical_id: &CorticalIdentifierBase64, body: Value) -> Result<CorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    let OwnCorticalAreaChanges { changes, read_only, unknown } = serde_json::from_value(body).unwrap();
    let edit = CorticalAreaEdit { cortical_id: cortical_id.clone(), changes, read_only, unknown };
    let request = CorticalAreaRequests::EditCorticalArea(EditCorticalAreaFeagiRequestMessage { author: Default::default(), edit });
    let CorticalAreaResponses::EditCorticalArea(result) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("wrong response") };
    result.map(|response| response.result)
}

/// [`edit`], of several areas
fn edit_multiple(
    requester: &mut Requester,
    cortical_ids: &[&CorticalIdentifierBase64],
    mut body: Value,
) -> Result<MultiCorticalAreaEdited, EditCorticalAreaFeagiRequestMessageError> {
    body["cortical_id_list"] = json!([]);
    let mut edit: MultiCorticalAreaEdit = serde_json::from_value(body).unwrap();
    edit.cortical_id_list = cortical_ids.iter().map(|id| (*id).clone()).collect();
    let request = CorticalAreaRequests::EditMultiCorticalArea(EditMultiCorticalAreaFeagiRequestMessage { author: Default::default(), edit });
    let CorticalAreaResponses::EditMultiCorticalArea(result) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("wrong response") };
    result.map(|response| response.result)
}

/// `before` with every one of `changes` applied
fn with(mut before: Value, changes: &Value) -> Value {
    for (key, value) in changes.as_object().unwrap() {
        assert!(before.get(key).is_some(), "{key} is not read back");
        before[key] = value.clone();
    }
    before
}

#[test]
fn name_and_position_are_only_edited_in_the_genome() {
    let asked = asked_by(|requester, marco, power| {
        let before = read(requester, &marco);
        let changes = json!({"cortical_name": "Renamed", "coordinates_3d": [1, -2, 3], "coordinates_2d": [4, -5]});
        edit(requester, &marco, changes.clone()).unwrap();
        assert_eq!(read(requester, &marco), with(before, &changes));

        // For any neuron model. Undefined 2D coordinates are ignored
        let before = read(requester, &power);
        edit(requester, &power, json!({"coordinates_3d": [7, 8, 9], "coordinates_2d": [null, null]})).unwrap();
        assert_eq!(read(requester, &power), with(before, &json!({"coordinates_3d": [7, 8, 9]})));
    });
    assert!(asked.is_empty());
}

#[test]
fn every_neural_parameter_is_edited_in_the_genome_and_the_connectome() {
    let asked = asked_by(|requester, marco, _| {
        let before = read(requester, &marco);
        // All representable in 32 bits, and different from the defaults
        let changes = json!({
            "neuron_fire_threshold": 2.5,
            "neuron_fire_threshold_increment": [0.5, 0.25, 0.125],
            "neuron_firing_threshold_limit": 8.0,
            "neuron_refractory_period": 3,
            "neuron_leak_coefficient": 0.5,
            "neuron_leak_variability": 0.25,
            "neuron_consecutive_fire_count": 4,
            "neuron_snooze_period": 5,
            "neuron_mp_charge_accumulation": false,
            "neuron_excitability": 0.75,
            "neuron_post_synaptic_potential": 6.5,
            "neuron_post_synaptic_potential_max": 7.5,
            "neuron_degeneracy_coefficient": 0.375,
            "neuron_psp_uniform_distribution": true,
            "neuron_mp_driven_psp": true,
        });
        for (key, value) in changes.as_object().unwrap() {
            assert_ne!(&before[key], value, "{key} would not change");
        }
        edit(requester, &marco, changes.clone()).unwrap();
        let edited = with(before, &changes);
        assert_eq!(read(requester, &marco), edited);

        // The others are left alone
        edit(requester, &marco, json!({"neuron_fire_threshold": 1.5})).unwrap();
        assert_eq!(read(requester, &marco), with(edited, &json!({"neuron_fire_threshold": 1.5})));
    });
    use ConnectomeAsked::{EditCorticalProperties, Resume};
    assert_eq!(asked, [EditCorticalProperties, Resume, EditCorticalProperties, Resume]);
}

#[test]
fn failed_edits_change_nothing() {
    let asked = asked_by(|requester, marco, power| {
        type Error = EditCorticalAreaFeagiRequestMessageError;
        let before = read(requester, &marco);
        let too_large = json!({"cortical_name": "Renamed", "neuron_leak_coefficient": 0.5, "neuron_fire_threshold": 1e300});
        assert!(matches!(edit(requester, &marco, too_large), Err(Error::InvalidInput)));
        assert_eq!(read(requester, &marco), before);

        let before = read(requester, &power);
        let unsupported = json!({"cortical_name": "Renamed", "neuron_fire_threshold": 2.0});
        assert!(matches!(edit(requester, &power, unsupported), Err(Error::UnsupportedNeuronModel)));
        assert_eq!(read(requester, &power), before);
    });
    assert!(asked.is_empty());
}

/// The same dimensions change nothing, and a density other than 1 is refused with the rest of the request not applied. Resizing to
/// other dimensions is in `cortical_area_delete_resize_requests`, which has an engine to do it
#[test]
fn the_same_dimensions_change_nothing_and_another_density_is_refused() {
    let asked = asked_by(|requester, marco, _| {
        type Error = EditCorticalAreaFeagiRequestMessageError;
        let before = read(requester, &marco);
        let dimensions = before["cortical_dimensions"].clone();
        edit(requester, &marco, json!({"cortical_dimensions": dimensions, "cortical_neuron_per_vox_count": 1})).unwrap();
        assert_eq!(read(requester, &marco), before);
        for other_density in [
            json!({"cortical_dimensions": [1, 2, 3], "neurons_per_voxel": 9, "cortical_name": "Renamed"}),
            json!({"cortical_dimensions": dimensions, "cortical_neuron_per_vox_count": 9}),
            json!({"neurons_per_voxel": 9}),
        ] {
            assert!(matches!(edit(requester, &marco, other_density), Err(Error::DensityNotSupported)));
            assert_eq!(read(requester, &marco), before);
        }
    });
    assert!(asked.is_empty());
}

/// The valid ID of no area
fn absent_id() -> CorticalIdentifierBase64 {
    serde_json::from_value(json!("AQDxQrOFg-I=")).unwrap()
}

/// The ID of an area by its name
fn id_of(requester: &mut Requester, name: &str) -> CorticalIdentifierBase64 {
    let request = CorticalAreaRequests::ReadCorticalIdNameMapping(ReadCorticalIdNameMappingFeagiRequestMessage {});
    let CorticalAreaResponses::ReadCorticalIdNameMapping(Ok(names)) = block_on_thread(requester.make_request(request)).unwrap() else {
        panic!("names could not be read")
    };
    names.mapping.into_iter().find(|(_, n)| n == name).unwrap().0
}

#[test]
fn several_areas_are_read_by_their_ids() {
    asked_by(|requester, marco, power| {
        let selection = CorticalAreaIdList { cortical_id_list: vec![marco.clone(), absent_id(), power.clone()] };
        let request = CorticalAreaRequests::CreateMultiCorticalAreaProperties(CreateMultiCorticalAreaPropertiesFeagiRequestMessage { selection });
        let CorticalAreaResponses::CreateMultiCorticalAreaProperties(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else {
            panic!("properties could not be read")
        };
        // BV goes over the top level keys, expecting each to be an ID
        let expected = json!({marco.as_str(): read(requester, &marco), power.as_str(): read(requester, &power)});
        assert_eq!(serde_json::to_value(&response).unwrap(), expected);
    });
}

#[test]
fn several_areas_are_edited_one_by_one() {
    let asked = asked_by(|requester, marco, _| {
        let polo = id_of(requester, "Polo");
        let (marco_before, polo_before) = (read(requester, &marco), read(requester, &polo));
        let edited = edit_multiple(requester, &[&marco, &polo], json!({
            "neuron_fire_threshold": 2.5,
            "coordinates_3d": [1, 2, 3],
            polo.as_str(): {"coordinates_3d": [4, 5, 6]},
        })).unwrap();
        assert_eq!(edited.cortical_ids, format!("{marco}, {polo}"));
        assert_eq!(read(requester, &marco), with(marco_before, &json!({"neuron_fire_threshold": 2.5, "coordinates_3d": [1, 2, 3]})));
        assert_eq!(read(requester, &polo), with(polo_before, &json!({"neuron_fire_threshold": 2.5, "coordinates_3d": [4, 5, 6]})));
    });
    use ConnectomeAsked::{EditCorticalProperties, Resume};
    assert_eq!(asked, [EditCorticalProperties, Resume, EditCorticalProperties, Resume]);
}

/// How BV moves areas in the circuit builder, which calls the position `coordinate_2d`
#[test]
fn several_areas_are_moved_in_the_circuit_builder() {
    let asked = asked_by(|requester, marco, power| {
        let (marco_before, power_before) = (read(requester, &marco), read(requester, &power));
        edit_multiple(requester, &[&marco, &power], json!({
            marco.as_str(): {"coordinate_2d": [10, -20]},
            power.as_str(): {"coordinate_2d": [30, 40]},
        })).unwrap();
        assert_eq!(read(requester, &marco), with(marco_before, &json!({"coordinates_2d": [10, -20]})));
        assert_eq!(read(requester, &power), with(power_before, &json!({"coordinates_2d": [30, 40]})));
    });
    assert!(asked.is_empty());
}

/// Including the areas before the one that can't be edited
#[test]
fn invalid_edits_of_several_areas_change_nothing() {
    let asked = asked_by(|requester, marco, power| {
        type Error = EditCorticalAreaFeagiRequestMessageError;
        let before = read(requester, &marco);
        let body = json!({"neuron_fire_threshold": 2.5});
        assert!(matches!(edit_multiple(requester, &[&marco, &power], body), Err(Error::UnsupportedNeuronModel)));
        let body = json!({"cortical_name": "Renamed"});
        assert!(matches!(edit_multiple(requester, &[&marco, &absent_id()], body), Err(Error::CorticalAreaNotFound)));
        let body = json!({"cortical_name": "Renamed", marco.as_str(): {"coordinate_2d": "here"}});
        assert!(matches!(edit_multiple(requester, &[&marco], body), Err(Error::InvalidInput)));
        assert_eq!(read(requester, &marco), before);
    });
    assert!(asked.is_empty());
}

/// The keys an error says can't be changed
fn refused_fields<T: core::fmt::Debug>(result: Result<T, EditCorticalAreaFeagiRequestMessageError>) -> String {
    match result {
        Err(EditCorticalAreaFeagiRequestMessageError::FieldsNotSupported(names)) => names.as_str().to_string(),
        other => panic!("{other:?}"),
    }
}

/// Also when they come with keys that could be changed, and at each place several areas can be edited from
#[test]
fn keys_that_cannot_be_changed_are_refused_by_name_and_nothing_changes() {
    let asked = asked_by(|requester, marco, _| {
        let polo = id_of(requester, "Polo");
        let before = (read(requester, &marco), read(requester, &polo));
        for (body, names) in [
            (json!({"neuron_init_lifespan": 9}), "neuron_init_lifespan"),
            (json!({"cortical_name": "Renamed", "neuron_fire_threshold": 2.5, "temporal_depth": 3, "ltm_eviction": "lru"}), "ltm_eviction, temporal_depth"),
            (json!({"parent_region_id": "elsewhere"}), "parent_region_id"),
            (json!({"leak_coefficent": 0.5}), "leak_coefficent"),
            (json!({
                "neuron_init_lifespan": 9, "neuron_lifespan_growth_rate": 9, "neuron_longterm_mem_threshold": 9, "temporal_depth": 9, "mp_learning_enabled": true,
            }), "mp_learning_enabled, neuron_init_lifespan, neuron_lifespan_growth_rate and 2 more"),
            (json!({"x".repeat(200): 1}), "1 with long names"),
        ] {
            assert_eq!(refused_fields(edit(requester, &marco, body.clone())), names);
            assert_eq!(refused_fields(edit_multiple(requester, &[&polo, &marco], body.clone())), names);
            assert_eq!(refused_fields(edit_multiple(requester, &[&polo, &marco], json!({"cortical_name": "Renamed", marco.as_str(): body}))), names);
        }
        // The changes of an area that isn't in the list
        assert_eq!(refused_fields(edit_multiple(requester, &[&polo], json!({marco.as_str(): {"cortical_name": "Renamed"}}))), marco.as_str());
        assert_eq!((read(requester, &marco), read(requester, &polo)), before);
    });
    assert!(asked.is_empty());
}

/// When BV undoes a deletion it sends what it had read of the area, with every number as a fraction
#[test]
fn keys_that_ask_for_nothing_are_accepted() {
    asked_by(|requester, marco, _| {
        let before = read(requester, &marco);
        let mut all = before.clone();
        // BV sends these without fractions, and not when undoing a deletion
        for key in ["coordinates_3d", "coordinates_2d"] {
            all.as_object_mut().unwrap().remove(key);
        }
        for value in all.as_object_mut().unwrap().values_mut() {
            if let Some(number) = value.as_f64() {
                *value = json!(number);
            }
        }
        edit(requester, &marco, all).unwrap();
        assert_eq!(read(requester, &marco), before);
        edit(requester, &marco, json!({"modulators": null, "cortical_name": "Renamed"})).unwrap();
        assert_eq!(read(requester, &marco), with(before, &json!({"cortical_name": "Renamed"})));
    });
}
