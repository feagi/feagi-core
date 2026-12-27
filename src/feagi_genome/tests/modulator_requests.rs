#![cfg(feature = "std")]
//! Modulators in the requests about connections and areas, by name as Brain Visualizer sends them, with a real burst engine behind them

use super::common;

use common::real_brain::{base_64, builder_with_learning, RealBrain};
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use serde_json::{json, Value};

/// Four areas, of which the last is watched by the threshold modulator "Alert" and the reward "Treat". The gate "Door" has the driver it
/// made. Nothing lists any of them
fn brain() -> (RealBrain, Vec<String>, String) {
    let mut next = 0;
    let (mut builder, layout) = builder_with_learning(
        4,
        0,
        move |below| {
            next += 1;
            next % below
        },
        None,
    );
    let settings = |kind| {
        ModulatorSettings::new(
            kind,
            100.0,
            ModulatorStrength::Fixed,
            ModulatorTiming {
                duration_bursts: 3,
                pause_bursts: 0,
            },
        )
        .unwrap()
    };
    let watched = Some(layout.areas[3].0);
    for (name, kind) in [("Alert", ModulatorKind::FiringThreshold), ("Treat", ModulatorKind::Reward)] {
        builder.add_modulator(None, name.to_string(), settings(kind), watched).unwrap();
    }
    let driver = common::real_brain::id::<CSTProcessingModulatorDriver>(77, 0);
    let neurogenesis = CSTProcessingModulatorDriver::new_default_spawning_request_for::<common::FIQ, NMFeagiLegacyQuantStandard32Bit>(())
        .export_internal_neurogenesis();
    let metadata = GenomeObjectMetadata::new("Door".to_string(), String::new());
    builder
        .add_modulator_with_own_driver(
            None,
            "Door".to_string(),
            settings(ModulatorKind::Gate),
            driver,
            metadata,
            Default::default(),
            layout.root,
            neurogenesis,
        )
        .unwrap();
    let ids = layout.areas.iter().map(|(id, _)| base_64(id).as_str().to_string()).collect();
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    (RealBrain::start(genome), ids, base_64(&driver).as_str().to_string())
}

/// A rule with only the keys Brain Visualizer always sends, and these changes
fn rule(changes: Value) -> Value {
    let mut rule = json!({
        "morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "synaptic_delay_bursts": 1
    });
    for (key, value) in changes.as_object().unwrap() {
        rule[key] = value.clone();
    }
    rule
}

fn learning(modulators: Value) -> Value {
    rule(
        json!({"plasticity_flag": true, "plasticity_constant": 1, "ltp_multiplier": 1, "ltd_multiplier": 1, "plasticity_window": 3, "modulators": modulators}),
    )
}

/// What a reply says of the modulators of a connection
fn listed(brain: &mut RealBrain, from: &str, to: &str) -> Value {
    json!(brain
        .mapping_rules(from, to)
        .iter()
        .map(|rule| rule.get("modulators").cloned().unwrap_or(Value::Null))
        .collect::<Vec<_>>())
}

#[test]
fn the_modulators_of_a_connection_are_set_read_back_and_sent_again_without_a_change() {
    let (mut brain, ids, _) = brain();
    let (from, to) = (&ids[0], &ids[1]);
    brain
        .edit_mapping_properties(from, to, json!([rule(json!({"modulators": ["Door", "Treat"]}))]))
        .unwrap();
    assert_eq!(listed(&mut brain, from, to), json!([["Door", "Treat"]]));
    brain.check_counts();

    // As Brain Visualizer does it: what was read goes back, with something else changed
    brain.steps_sent();
    let read = brain.mapping_rules(from, to);
    assert_eq!(brain.edit_mapping_properties(from, to, json!(read)).unwrap()["apply_mode"], "in_place");
    assert_eq!(brain.steps_sent(), 0);
    let mut stronger = read[0].clone();
    stronger["postSynapticCurrent_multiplier"] = json!(2.0);
    assert_eq!(
        brain.edit_mapping_properties(from, to, json!([stronger])).unwrap()["apply_mode"],
        "rebuilt"
    );
    assert_eq!(listed(&mut brain, from, to), json!([["Door", "Treat"]]));

    // Only the list changes. Without the key there is none
    let changed = |modulators: Value| json!([rule(json!({"postSynapticCurrent_multiplier": 2.0, "modulators": modulators}))]);
    for (sent, then) in [
        (changed(json!(["Treat"])), json!([["Treat"]])),
        (changed(json!([])), json!([null])),
        (changed(json!(["Door"])), json!([["Door"]])),
    ] {
        assert_eq!(brain.edit_mapping_properties(from, to, sent).unwrap()["apply_mode"], "in_place");
        assert_eq!(listed(&mut brain, from, to), then);
    }
    brain
        .edit_mapping_properties(from, to, json!([rule(json!({"postSynapticCurrent_multiplier": 2.0}))]))
        .unwrap();
    assert_eq!(listed(&mut brain, from, to), json!([null]));
    brain.check_counts();
    assert!(brain.is_bursting());
    brain.stop();
}

#[test]
fn modulators_a_connection_can_not_have_are_refused_by_name_and_change_nothing() {
    let (mut brain, ids, _) = brain();
    let (from, to, watched) = (&ids[0], &ids[1], &ids[3]);
    brain.edit_mapping_properties(from, to, json!([learning(json!(["Treat"]))])).unwrap();
    let before = brain.mapping_rules(from, to);
    let cases = [
        (to, json!(["Nobody"]), "UnknownModulator"),
        (to, json!(["Door", "Door"]), "InvalidModulators"),
        // It acts on areas
        (to, json!(["Alert"]), "InvalidModulators"),
        // Its firing rewards the first connection
        (watched, json!([]), "LearningIntoRewardDriver"),
    ];
    for (to, modulators, error) in cases {
        assert_eq!(
            brain.edit_mapping_properties(from, to, json!([learning(modulators)])).unwrap_err(),
            json!(error)
        );
    }
    assert_eq!(brain.mapping_rules(from, to), before);
    assert_eq!(brain.mapping_pairs().len(), 2);
    assert!(brain.is_bursting());
    brain.stop();
}

#[test]
fn the_modulators_of_an_area_are_set_and_read_back_with_the_other_changes() {
    let (mut brain, ids, driver) = brain();
    let list = |brain: &mut RealBrain, id: &str| brain.area_properties(id)["properties"].get("modulators").cloned();
    assert_eq!(list(&mut brain, &ids[1]), None);
    brain
        .edit(
            &ids[1],
            json!({"modulators": ["Alert"], "neuron_fire_threshold": 2.0, "cortical_dimensions": [2, 2, 2]}),
        )
        .unwrap();
    assert_eq!(list(&mut brain, &ids[1]), Some(json!(["Alert"])));
    assert_eq!(brain.area_properties(&ids[1])["neuron_fire_threshold"], 2.0);
    // Other edits keep the list
    brain.edit(&ids[1], json!({"cortical_dimensions": [3, 1, 1]})).unwrap();
    assert_eq!(list(&mut brain, &ids[1]), Some(json!(["Alert"])));
    brain.check_counts();
    for (modulators, error) in [
        (json!(["Nobody"]), "UnknownModulator"),
        (json!(["Alert", "Alert"]), "InvalidModulators"),
        (json!(["Door"]), "InvalidModulators"),
    ] {
        assert_eq!(
            brain
                .edit(&ids[1], json!({"modulators": modulators, "cortical_dimensions": [1, 1, 1]}))
                .unwrap_err(),
            json!(error)
        );
    }
    assert_eq!(brain.area_properties(&ids[1])["cortical_dimensions"], json!([3, 1, 1]));
    brain
        .edit_multi(json!({"cortical_id_list": [ids[0], ids[1], ids[2]], "modulators": ["Alert"]}))
        .unwrap();
    brain.edit(&ids[1], json!({"modulators": []})).unwrap();
    assert_eq!([0, 1, 2].map(|area| list(&mut brain, &ids[area]).is_some()), [true, false, true]);

    // The area that Door made. Brain Visualizer knows it by its group
    let area = brain.geometry()[&driver].clone();
    assert_eq!(
        (area["cortical_group"].clone(), area["cortical_type"].clone()),
        (json!("MODULATOR"), json!("custom"))
    );
    assert_eq!(brain.area_properties(&driver)["area_type"], "Modulator");
    for changes in [
        json!({"neuron_consecutive_fire_count": 4}),
        json!({"neuron_snooze_period": 1}),
        json!({"neuron_refractory_period": 1}),
        json!({"cortical_dimensions": [1, 2, 1]}),
    ] {
        assert_eq!(brain.edit(&driver, changes).unwrap_err(), json!("AreaBelongsToModulator"));
    }
    brain
        .edit(
            &driver,
            json!({"cortical_name": "Bell", "neuron_fire_threshold": 0.5, "cortical_dimensions": [1, 1, 1]}),
        )
        .unwrap();
    assert_eq!(brain.delete(&driver).unwrap_err(), json!("AreaBelongsToModulator"));
    assert_eq!(brain.delete_many(&[&ids[0], &driver]).unwrap_err(), json!("AreaBelongsToModulator"));
    assert!(brain.is_bursting());
    brain.stop();
}

#[test]
fn deleting_a_watched_area_names_the_modulators_that_nothing_starts_any_more_and_their_users() {
    let (mut brain, ids, _) = brain();
    brain.edit(&ids[0], json!({"modulators": ["Alert"]})).unwrap();
    brain.edit(&ids[2], json!({"modulators": ["Alert"]})).unwrap();
    brain
        .edit_mapping_properties(&ids[0], &ids[1], json!([rule(json!({"modulators": ["Treat"]}))]))
        .unwrap();
    assert!(brain.delete(&ids[2]).unwrap()["modulators_without_driver"].is_null());
    let reply = brain.delete(&ids[3]).unwrap();
    assert_eq!(reply["message"], "Cortical area deleted");
    assert_eq!(
        reply["modulators_without_driver"],
        json!({"modulators": 2, "first_modulator": "Alert", "users": 2, "first_user": {"cortical_area": ids[0]}})
    );
    // They are still listed
    assert_eq!(listed(&mut brain, &ids[0], &ids[1]), json!([["Treat"]]));
    brain.check_counts();
    let reply = brain.delete_many(&[&ids[0]]).unwrap();
    assert!(reply["modulators_without_driver"].is_null());
    brain.stop();
}
