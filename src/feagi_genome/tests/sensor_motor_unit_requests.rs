#![cfg(feature = "std")]
//! Listing, making and resizing the areas of sensor and motor units through the genome manager, with a real burst engine behind it. After
//! each call the engine has the neurons and synapses the genome says, and a refused call changes nothing

use super::common;

use common::real_brain::{genome, unit_message, Layout, RealBrain};
use serde_json::{json, Value};

/// The absolute and linear codings of a signed and an unsigned percentage of one value, as in the lists of units
const SIGNED: u16 = 5;
const UNSIGNED: u16 = 1;
const INCREMENTAL: u16 = 1 << 8;
const FRACTIONAL: u16 = 1 << 9;

fn brain() -> (RealBrain, Layout) {
    // Small areas of the same size, as these tests are not about them
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    (RealBrain::start(genome), layout)
}

fn ids(reply: &Value) -> Vec<String> {
    reply["cortical_ids"]
        .as_str()
        .unwrap()
        .split(", ")
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

fn assert_has(value: &Value, wanted: Value) {
    for (key, wanted) in wanted.as_object().unwrap() {
        assert_eq!(&value[key], wanted, "{key}");
    }
}

#[test]
fn the_templates_and_types_are_those_of_the_old_core() {
    let (mut brain, _) = brain();
    let templates = brain.templates();
    let [sensors, motors] = brain.unit_types();
    assert_eq!((sensors.as_object().unwrap().len(), motors.as_object().unwrap().len()), (20, 17));
    let mut keys: Vec<&String> = sensors.as_object().unwrap().keys().chain(motors.as_object().unwrap().keys()).collect();
    keys.sort();
    let mut template_keys: Vec<&String> = templates.as_object().unwrap().keys().collect();
    template_keys.sort();
    assert_eq!(keys, template_keys);

    let percentage = |frames: &str, placement: &str, number: u16| json!({"variant": "Percentage", "frame_change_handling": frames, "percentage_positioning": placement, "config_value": number});
    let motor = &templates["omot"];
    assert_has(
        motor,
        json!({"type": "motor", "friendly_name": "Rotary Motor", "cortical_id_prefix": "mot", "number_of_cortical_areas": 1, "description": "Motor output: Rotary Motor"}),
    );
    assert_eq!(
        templates["isvm"]["subunits"]["0"]["supported_data_types"],
        json!([
            percentage("Absolute", "Linear", 1),
            percentage("Absolute", "Fractional", 513),
            percentage("Incremental", "Linear", 257),
            percentage("Incremental", "Fractional", 769)
        ])
    );
    // One column per channel has no room for a signed value that is fractional, so it is not offered
    let numbers: Vec<&Value> = motor["subunits"]["0"]["supported_data_types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|coding| &coding["config_value"])
        .collect();
    assert_eq!(numbers, [&json!(5), &json!(261)]);
    // No placement for what is not a percentage, and true / false counts as absolute
    assert_eq!(
        templates["idgp"]["subunits"]["0"]["supported_data_types"],
        json!([{"variant": "Boolean", "frame_change_handling": "Absolute", "percentage_positioning": null, "config_value": 0}])
    );
    let vision = &templates["isvi"];
    assert_has(
        vision,
        json!({"type": "sensory", "number_of_cortical_areas": 9, "description": "Sensory input: Segmented Vision"}),
    );
    assert_eq!(vision["subunits"].as_object().unwrap().len(), 9);

    assert_has(
        &motors["omot"],
        json!({"description": "Rotary Motor", "encodings": ["absolute", "incremental"], "formats": ["linear"], "units": 1, "resolution": [1, 1, 1], "structure": "asymmetric"}),
    );
    assert_has(&sensors["iimg"], json!({"formats": [], "resolution": [128, 128, 3]}));
    assert_has(&sensors["idpt"], json!({"formats": [], "resolution": [64, 64, 1]}));
    // Only what a unit really has
    assert_has(&sensors["idgp"], json!({"encodings": ["absolute"], "formats": []}));
    assert_has(&motors["opse"], json!({"formats": ["linear", "fractional"], "units": 3}));
    assert_eq!(motors["opse"]["unit_default_topology"]["1"]["dimensions"], json!([2, 1, 20]));
    brain.stop();
}

#[test]
fn the_numbers_an_area_is_read_with_make_it_again() {
    let (mut brain, _) = brain();
    // A servo has three areas and more than one coding, none of these the default
    let made = brain.create_unit(unit_message("opse", "OPU", 2, &[(0, UNSIGNED | FRACTIONAL)])).unwrap();
    let numbers = |made: &Value| -> Vec<(u64, u64)> {
        let areas = made["areas"].as_array().unwrap();
        areas.iter().map(|area| (area["subunit_id"].as_u64().unwrap(), area["data_type_config"].as_u64().unwrap())).collect()
    };
    let read = numbers(&made);
    assert_eq!((read.len(), read[0]), (3, (0, u64::from(UNSIGNED | FRACTIONAL))));
    for id in ids(&made) {
        brain.delete(&id).unwrap();
    }

    let read: Vec<(u8, u16)> = read.iter().map(|&(area, number)| (area as u8, number as u16)).collect();
    let again = brain.create_unit(unit_message("opse", "OPU", 2, &read)).unwrap();
    brain.check_counts();
    assert_eq!(numbers(&again), numbers(&made));
}

#[test]
fn a_unit_is_made_and_read_back() {
    let (mut brain, layout) = brain();
    assert_eq!(brain.unit_area_ids(), [Vec::<String>::new(), Vec::new()]);

    let mut message = unit_message("omot", "OPU", 4, &[(0, SIGNED | INCREMENTAL)]);
    message.group_id = Some(300);
    message.cortical_name = Some(" Wheels ".to_string());
    message.coordinates_2d = Some([Some(7), Some(8)]);
    let made = brain.create_unit(message).unwrap();
    brain.check_counts();
    assert_has(&made, json!({"message": "Created 1 cortical areas", "unit_count": 1}));
    let id = made["cortical_id"].as_str().unwrap().to_string();
    assert_eq!(ids(&made), std::slice::from_ref(&id));
    assert_eq!(brain.unit_area_ids(), [vec![], vec![id.clone()]]);
    assert!(brain.region_areas(&layout.root).contains(&id));

    let area = brain.area_properties(&id);
    assert_eq!(made["areas"], json!([area]));
    assert_has(
        &area,
        json!({
            "cortical_name": "Wheels", "cortical_group": "OPU", "cortical_type": "opu", "cortical_subtype": "omot",
            "cortical_dimensions": [4, 1, 9], "cortical_dimensions_per_device": [1, 1, 9], "dev_count": 4,
            "unit_id": 300, "group_id": 300, "subunit_id": 0, "coordinates_2d": [7, 8],
            "coding_signage": "Percentage Signed", "coding_behavior": "Incremental", "coding_type": "Linear",
            "data_type_config": SIGNED | INCREMENTAL,
            "encoding_type": "Incremental", "encoding_format": "Linear",
            "coding_options": {"signage_options": ["Percentage Signed"], "behavior_options": ["Absolute", "Incremental"], "coding_type_options": ["Linear"]},
        }),
    );

    // Areas that aren't of a unit have none of it
    let custom = common::real_brain::base_64(&layout.areas[0].0).as_str().to_string();
    assert_has(
        &brain.area_properties(&custom),
        json!({"cortical_subtype": null, "unit_id": null, "dev_count": null, "coding_options": null, "data_type_config": null}),
    );

    // Each area where the table puts it from the position given, with its own name
    let made = brain
        .create_unit(unit_message("isvi", "IPU", 1, &(0..9).map(|area| (area, 9)).collect::<Vec<_>>()))
        .unwrap();
    brain.check_counts();
    assert_eq!((ids(&made).len(), brain.unit_area_ids()[0].len()), (9, 9));
    let templates = brain.templates();
    for area in made["areas"].as_array().unwrap() {
        let place = &templates["isvi"]["subunits"][area["subunit_id"].to_string()]["relative_position"];
        let wanted: Vec<i64> = [10, 20, 30]
            .iter()
            .zip(place.as_array().unwrap())
            .map(|(from, by)| from + by.as_i64().unwrap())
            .collect();
        assert_eq!(area["coordinates_3d"], json!(wanted));
        assert_ne!(area["cortical_name"], "");
        assert_has(area, json!({"coding_type": "Not Applicable", "coding_signage": "Cartesian Plane"}));
    }
    brain.stop();
}

#[test]
fn asking_again_changes_nothing_or_completes_the_unit() {
    let (mut brain, _) = brain();
    let servo = |channels| unit_message("opse", "OPU", channels, &[(0, UNSIGNED), (1, UNSIGNED | INCREMENTAL), (2, UNSIGNED)]);
    let made = ids(&brain.create_unit(servo(2)).unwrap());
    assert_eq!(made.len(), 3);

    // As the old core answers: an area that is as asked for already is not named
    let unchanged = json!({"message": "Created 0 cortical areas", "cortical_id": "", "cortical_ids": "", "unit_count": 0, "areas": [], "forgotten_memories": null, "resized_twins": null});
    let _ = brain.steps_sent();
    assert_eq!(brain.create_unit(servo(2)).unwrap(), unchanged);
    assert_eq!(brain.steps_sent(), 0);

    // With another number of channels the areas are resized
    let sizes = |brain: &mut RealBrain| [&made[0], &made[1], &made[2]].map(|id| brain.area_properties(id)["cortical_dimensions"].clone());
    assert_eq!(sizes(&mut brain)[0], json!([2, 1, 20]));
    let resized = brain.create_unit(servo(5)).unwrap();
    brain.check_counts();
    assert_eq!(
        resized,
        json!({"message": "Created 0 cortical areas, resized 3", "cortical_id": made[0], "cortical_ids": made.join(", "), "unit_count": 3, "areas": [], "forgotten_memories": null, "resized_twins": null}),
    );
    assert_eq!(sizes(&mut brain)[0], json!([5, 1, 20]));

    // Areas that are missing are made, and the others resized
    brain.delete(&made[1]).unwrap();
    let completed = brain.create_unit(servo(2)).unwrap();
    brain.check_counts();
    assert_has(&completed, json!({"message": "Created 1 cortical areas, resized 2", "unit_count": 3}));
    let all = ids(&completed);
    assert_eq!(all[1..], [made[0].clone(), made[2].clone()]);
    assert_eq!(completed["cortical_id"], json!(all[0]));
    assert_eq!(completed["areas"].as_array().unwrap().len(), 1);
    assert_has(
        &completed["areas"][0],
        json!({"cortical_id": all[0], "subunit_id": 1, "cortical_dimensions": [4, 1, 20]}),
    );
    assert_eq!(brain.area_properties(&made[0])["cortical_dimensions"], json!([2, 1, 20]));

    // Another group and another coding are other units
    let mut other_group = servo(5);
    other_group.unit_id = Some(1);
    assert_eq!(brain.create_unit(other_group).unwrap()["unit_count"], 3);
    let fractional = unit_message("opse", "OPU", 5, &[(0, UNSIGNED | FRACTIONAL)]);
    assert_eq!(brain.create_unit(fractional).unwrap()["unit_count"], 3);
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_unit_area_is_resized_by_its_channels() {
    let (mut brain, _) = brain();
    let id = ids(&brain.create_unit(unit_message("isvm", "IPU", 4, &[(0, UNSIGNED)])).unwrap()).remove(0);
    let mut check = |changes: Value, dimensions: [u32; 3], per_channel: [u32; 3], channels: u32| {
        brain.edit(&id, changes.clone()).unwrap_or_else(|error| panic!("{changes}: {error}"));
        brain.check_counts();
        assert_has(
            &brain.area_properties(&id),
            json!({"cortical_dimensions": dimensions, "cortical_dimensions_per_device": per_channel, "dev_count": channels}),
        );
    };
    // Each channel keeps its size
    check(json!({"dev_count": 6}), [6, 1, 20], [1, 1, 20], 6);
    // The channels keep their number
    check(json!({"cortical_dimensions_per_device": [1, 1, 10]}), [6, 1, 10], [1, 1, 10], 6);
    check(json!({"cortical_dimensions": {"x": 6, "y": 1, "z": 30}}), [6, 1, 30], [1, 1, 30], 6);
    check(
        json!({"dev_count": 3, "cortical_dimensions_per_device": [1, 1, 5]}),
        [3, 1, 5],
        [1, 1, 5],
        3,
    );
    // Some programs send the size of the whole along, under either name, and with every number as a fraction
    check(
        json!({"dev_count": 2.0, "cortical_dimensions_per_device": [1.0, 1.0, 5.0], "cortical_dimensions": [2, 1, 5]}),
        [2, 1, 5],
        [1, 1, 5],
        2,
    );
    check(
        json!({"dev_count": 3, "cortical_dimensions_per_device": [1, 1, 5], "cortical_dimensions": [3, 1, 5]}),
        [3, 1, 5],
        [1, 1, 5],
        3,
    );
    check(json!({"dev_count": 4, "cortical_dimensions": [4, 1, 6]}), [4, 1, 6], [1, 1, 6], 4);
    let id = ids(&brain.create_unit(unit_message("iimg", "IPU", 1, &[(0, 9)])).unwrap()).remove(0);
    // Only the genome knows how many channels share a width
    let steps = brain.steps_sent();
    assert!(steps > 0);
    brain.edit(&id, json!({"dev_count": 2, "cortical_dimensions": [128, 128, 3]})).unwrap();
    assert_eq!(brain.steps_sent(), 0);
    assert_has(
        &brain.area_properties(&id),
        json!({"cortical_dimensions": [128, 128, 3], "cortical_dimensions_per_device": [64, 128, 3], "dev_count": 2}),
    );
    brain.stop();
}

#[test]
fn what_a_unit_cant_have_is_refused_and_changes_nothing() {
    let (mut brain, layout) = brain();
    let servo = ids(&brain.create_unit(unit_message("isvm", "IPU", 4, &[(0, UNSIGNED)])).unwrap()).remove(0);
    let custom = common::real_brain::base_64(&layout.areas[0].0).as_str().to_string();
    let regions = [layout.root, layout.region];
    let before = brain.dump(&regions);

    let mut dense = unit_message("omot", "OPU", 1, &[(0, SIGNED)]);
    dense.neurons_per_voxel = Some(2);
    let mut deep = unit_message("omot", "OPU", 1, &[(0, SIGNED)]);
    deep.per_device_dimensions = Some([1, 1, 1025]);
    let mut stray = unit_message("omot", "OPU", 1, &[(0, SIGNED)]);
    stray.per_device_dimensions_by_subunit = Some([(1, [1, 1, 1])].into());
    // Fits a unit of the group, but one that is there cannot take the depth
    let mut existing = unit_message("isvm", "IPU", 4, &[(0, UNSIGNED)]);
    existing.per_device_dimensions = Some([2, 1, 20]);
    for (message, wanted) in [
        (unit_message("omot", "Motor", 1, &[(0, SIGNED)]), json!("InvalidCorticalType")),
        (unit_message("omot", "IPU", 1, &[(0, SIGNED)]), json!("UnknownUnit")),
        (unit_message("zzzz", "OPU", 1, &[(0, SIGNED)]), json!("UnknownUnit")),
        (unit_message("omot", "OPU", 0, &[(0, SIGNED)]), json!("InvalidDeviceCount")),
        (unit_message("omot", "OPU", 65536, &[(0, SIGNED)]), json!("InvalidDeviceCount")),
        (dense, json!("DensityNotSupported")),
        (unit_message("omot", "OPU", 1, &[(1, SIGNED)]), json!({"NoSuchSubunit": {"subunit": 1}})),
        (stray, json!({"NoSuchSubunit": {"subunit": 1}})),
        (
            unit_message("omot", "OPU", 1, &[(0, UNSIGNED)]),
            json!({"DataTypeConfigNotSupported": {"subunit": 0, "config": 1}}),
        ),
        (
            unit_message("omot", "OPU", 1, &[(0, SIGNED | FRACTIONAL)]),
            json!({"DataTypeConfigNotSupported": {"subunit": 0, "config": 517}}),
        ),
        (unit_message("omot", "OPU", 1, &[]), json!({"MissingDataTypeConfig": {"subunit": 0}})),
        (
            unit_message("opse", "OPU", 1, &[(0, UNSIGNED), (1, UNSIGNED | INCREMENTAL | FRACTIONAL)]),
            json!("DataTypeConfigsDontMatch"),
        ),
    ] {
        assert_eq!(brain.create_unit(message).unwrap_err(), wanted);
        assert_eq!(brain.dump(&regions), before);
    }
    for message in [deep, existing] {
        let error = brain.create_unit(message).unwrap_err();
        assert!(error.get("UnitRefused").is_some(), "{error}");
        assert_eq!(brain.dump(&regions), before);
    }

    for (id, changes, wanted) in [
        (&servo, json!({"dev_count": 0}), json!("InvalidDeviceCount")),
        (&servo, json!({"cortical_dimensions_per_device": [1, 1, 0.5]}), json!("InvalidInput")),
        (
            &servo,
            json!({"cortical_dimensions": [5, 1, 20]}),
            json!({"ChannelsDontDivideWidth": {"width": 5, "channels": 4}}),
        ),
        (
            &servo,
            json!({"dev_count": 3, "cortical_dimensions": [4, 1, 20]}),
            json!({"ChannelsDontDivideWidth": {"width": 4, "channels": 3}}),
        ),
        (
            &servo,
            json!({"dev_count": 2, "cortical_dimensions_per_device": [1, 1, 5], "cortical_dimensions": [3, 1, 5]}),
            json!("SizesDisagree"),
        ),
        (
            &servo,
            json!({"coding_signage": "another", "unit_id": 7}),
            json!({"FieldsNotSupported": "coding_signage, unit_id"}),
        ),
        (&custom, json!({"dev_count": 2}), json!("AreaHasNoChannels")),
        (&custom, json!({"cortical_dimensions_per_device": [1, 1, 1]}), json!("AreaHasNoChannels")),
    ] {
        assert_eq!(brain.edit(id, changes.clone()).unwrap_err(), wanted, "{changes}");
        assert_eq!(brain.dump(&regions), before);
    }
    for changes in [
        json!({"cortical_dimensions": [8, 1, 20]}),
        json!({"cortical_dimensions_per_device": [1, 1, 1025]}),
        json!({"cortical_dimensions_per_device": [1, 1, 0]}),
    ] {
        let error = brain.edit(&servo, changes.clone()).unwrap_err();
        assert!(error.get("UnitRefused").is_some() || error == json!("InvalidInput"), "{changes}: {error}");
        assert_eq!(brain.dump(&regions), before);
    }
    brain.check_counts();
    brain.stop();
}

#[test]
fn areas_move_to_other_groups_all_or_none_and_keep_their_id_and_mappings() {
    let (mut brain, layout) = brain();
    let mut motor = |group: u16| {
        let mut message = unit_message("omot", "OPU", 2, &[(0, SIGNED)]);
        message.unit_id = Some(group);
        ids(&brain.create_unit(message).unwrap()).remove(0)
    };
    let [first, second, third] = [motor(0), motor(1), motor(2)];
    let sensor = ids(&brain.create_unit(unit_message("isvm", "IPU", 4, &[(0, UNSIGNED)])).unwrap()).remove(0);
    let custom = common::real_brain::base_64(&layout.areas[0].0).as_str().to_string();
    brain
        .edit_mapping_properties(
            &custom,
            &first,
            json!([{"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1, "plasticity_flag": false}]),
        )
        .unwrap();
    let pairs = brain.mapping_pairs();
    assert!(pairs.contains(&[custom.clone(), first.clone()]));
    let same = |id: &String| json!({"old_id": id, "new_id": id});
    let [root, region] = [layout.root, layout.region];

    // Two swap, one stays where it is, and one goes to a group that only another kind of unit has
    brain.steps_sent();
    let all = json!([
        {"cortical_id": first, "group_id": 1}, {"cortical_id": second, "group_id": 0}, {"cortical_id": third, "group_id": 2}, {"cortical_id": sensor, "group_id": 65535},
    ]);
    assert_eq!(
        brain.move_groups(all).unwrap(),
        json!({"moved": [same(&first), same(&second), same(&sensor)]})
    );
    for (id, group) in [(&first, 1), (&second, 0), (&third, 2), (&sensor, 65535)] {
        assert_has(&brain.area_properties(id), json!({"unit_id": group, "group_id": group}));
    }
    assert_eq!(brain.mapping_pairs(), pairs);
    // The connectome was not touched
    assert_eq!(brain.steps_sent(), 0);
    brain.check_counts();
    assert!(brain.is_bursting());

    // The unit of a group is now the area that moved there, so asking for it finds that one
    let mut message = unit_message("omot", "OPU", 2, &[(0, SIGNED)]);
    message.unit_id = Some(1);
    assert_eq!(brain.create_unit(message).unwrap()["areas"], json!([]));

    let before = brain.dump(&[root, region]);
    for (moves, wanted) in [
        (json!([]), "InvalidInput"),
        (
            json!([{"cortical_id": sensor, "group_id": 3}, {"cortical_id": "AQDIAAMEBcg=", "group_id": 3}]),
            "CorticalAreaNotFound",
        ),
        (
            json!([{"cortical_id": sensor, "group_id": 3}, {"cortical_id": custom, "group_id": 3}]),
            "NotOfAUnit",
        ),
        (
            json!([{"cortical_id": sensor, "group_id": 3}, {"cortical_id": sensor, "group_id": 4}]),
            "ListedTwice",
        ),
        // Taken by one that stays, by one listed that stays, and by another that moves
        (
            json!([{"cortical_id": sensor, "group_id": 3}, {"cortical_id": first, "group_id": 2}]),
            "GroupTaken",
        ),
        (
            json!([{"cortical_id": first, "group_id": 2}, {"cortical_id": third, "group_id": 2}]),
            "GroupTaken",
        ),
        (
            json!([{"cortical_id": first, "group_id": 9}, {"cortical_id": second, "group_id": 9}]),
            "GroupTaken",
        ),
    ] {
        assert_eq!(brain.move_groups(moves.clone()), Err(json!(wanted)), "{moves}");
        assert_eq!(brain.dump(&[root, region]), before, "{wanted}");
    }
    brain.stop();
}
