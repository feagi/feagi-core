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

/// Loads the essentials genome, then runs `requests` with the IDs of Marco (Feagi Legacy) and Power.
/// Gives what the connectome was asked to do after the genome was loaded
fn asked_by(requests: impl FnOnce(&mut Requester, CorticalIdentifierBase64, CorticalIdentifierBase64)) -> Vec<ConnectomeAsked> {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap()).export_as_storage_genome_lite();
    let number_asked_on_load = genome.get_cortical_areas().len() + 2; // The burst rate and resuming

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
    let request = CorticalAreaRequests::CreateCorticalAreaProperties(CreateCorticalAreaPropertiesFeagiRequestMessage { cortical_id: cortical_id.clone() });
    let CorticalAreaResponses::CreateCorticalAreaProperties(Ok(response)) = block_on_thread(requester.make_request(request)).unwrap() else {
        panic!("properties could not be read")
    };
    serde_json::to_value(&response).unwrap()["properties"].clone()
}

/// Edits whatever is in `changes`, by the keys BV sends
fn edit(
    requester: &mut Requester,
    cortical_id: &CorticalIdentifierBase64,
    changes: Value,
) -> Result<EditCorticalAreaFeagiRequestMessageResponse, EditCorticalAreaFeagiRequestMessageError> {
    macro_rules! message {
        ($($field:ident),* $(,)?) => {{
            for key in changes.as_object().unwrap().keys() {
                assert!([$(stringify!($field)),*].contains(&key.as_str()), "{key} can't be edited");
            }
            EditCorticalAreaFeagiRequestMessage {
                cortical_id: cortical_id.clone(),
                // Missing keys are null, so None
                $($field: serde_json::from_value(changes[stringify!($field)].clone()).unwrap(),)*
            }
        }};
    }
    let request = CorticalAreaRequests::EditCorticalArea(message!(
        cortical_name, coordinates_3d, coordinates_2d, neuron_fire_threshold, neuron_fire_threshold_increment, neuron_firing_threshold_limit,
        neuron_refractory_period, neuron_leak_coefficient, neuron_leak_variability, neuron_consecutive_fire_count, neuron_snooze_period,
        neuron_mp_charge_accumulation, neuron_excitability, neuron_post_synaptic_potential, neuron_post_synaptic_potential_max,
        neuron_degeneracy_coefficient, neuron_psp_uniform_distribution, neuron_mp_driven_psp,
    ));
    let CorticalAreaResponses::EditCorticalArea(result) = block_on_thread(requester.make_request(request)).unwrap() else { panic!("wrong response") };
    result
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
