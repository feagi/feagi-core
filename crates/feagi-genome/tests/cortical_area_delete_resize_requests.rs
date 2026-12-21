#![cfg(feature = "std")]
//! Creating, moving, resizing and deleting cortical areas through the genome manager, with a real burst engine behind it. After each call
//! the lists of areas and mappings, the regions and the places in the visualization are those the engine has, and a refused call changes
//! nothing and leaves the engine bursting. A core area can't be named here: the text of its ID is refused when a request is read, which
//! the unit tests of the designer cover as `CoreAreaNotDeletable` and `CoreAreaNotResizable`

mod common;

use common::real_brain::{base_64, genome, Layout, RealBrain};
use serde_json::json;

/// The same numbers every run
fn numbers(seed: u64) -> impl FnMut(usize) -> usize {
    let mut state = seed | 1;
    move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    }
}

fn brain() -> (RealBrain, Layout) {
    let (genome, layout) = genome(6, 8, numbers(7));
    (RealBrain::start(genome), layout)
}

fn text(id: &feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier) -> String {
    base_64(id).as_str().to_string()
}

#[test]
fn every_call_works_and_answers_with_the_fields_of_the_old_interface() {
    let (mut brain, layout) = brain();
    brain.check_counts();
    let ids: Vec<String> = layout.areas.iter().map(|(id, _)| text(id)).collect();

    // Create
    let created = brain.create(&layout.region, [2, 3, 4], None).unwrap();
    assert_eq!(created["message"], "Custom cortical area created successfully");
    assert_eq!(created["cortical_name"], "Created");
    let new_id = created["cortical_id"].as_str().unwrap().to_string();
    brain.check_counts();
    println!("create: {created}");

    // Move, with the position as an array, then as keys
    let moved = brain.edit(&new_id, json!({"coordinates_3d": [5, 6, 7]})).unwrap();
    println!("move: {moved}");
    brain.edit(&new_id, json!({"coordinates_3d": {"x": 8, "y": 9, "z": 10}})).unwrap();
    assert_eq!(brain.geometry()[&new_id]["coordinates_3d"], json!([8, 9, 10]));

    // Resize, with the dimensions as an array, then as keys, along with another change
    let resized = brain.edit(&new_id, json!({"cortical_dimensions": [3, 3, 3]})).unwrap();
    println!("resize: {resized}");
    assert_eq!(brain.geometry()[&new_id]["cortical_dimensions"], json!([3, 3, 3]));
    brain.edit(&new_id, json!({"cortical_dimensions": {"x": 1, "y": 2, "z": 5}, "neuron_fire_threshold": 2.5, "cortical_name": "Renamed"})).unwrap();
    assert_eq!(brain.geometry()[&new_id]["cortical_dimensions"], json!([1, 2, 5]));
    assert_eq!(brain.geometry()[&new_id]["cortical_name"], "Renamed");
    brain.check_counts();

    // An area with mappings in, out and onto itself, in the middle of the visualization, and the same size again
    let mapped = brain.mapping_pairs().iter().find(|[from, to]| from == to).map(|[id, _]| id.clone()).or_else(|| brain.mapping_pairs().first().map(|[id, _]| id.clone())).unwrap();
    let dimensions = brain.geometry()[&mapped]["cortical_dimensions"].clone();
    let before = brain.dump(&[layout.region]);
    brain.edit(&mapped, json!({"cortical_dimensions": dimensions})).unwrap();
    assert_eq!(brain.dump(&[layout.region]), before, "the same size changed something");
    brain.edit(&mapped, json!({"cortical_dimensions": [4, 4, 2]})).unwrap();
    brain.check_counts();
    assert_ne!(brain.dump(&[layout.region]), before);

    // Several at once, the second with its own size
    let several = brain.edit_multi(json!({"cortical_id_list": [ids[1], ids[2]], "cortical_dimensions": [2, 2, 2], ids[2].as_str(): {"cortical_dimensions": {"x": 3, "y": 1, "z": 1}}})).unwrap();
    println!("resize several: {several}");
    assert_eq!(brain.geometry()[&ids[1]]["cortical_dimensions"], json!([2, 2, 2]));
    assert_eq!(brain.geometry()[&ids[2]]["cortical_dimensions"], json!([3, 1, 1]));
    brain.check_counts();

    // Delete one, then several, with an ID twice
    let deleted = brain.delete(&new_id).unwrap();
    assert_eq!(deleted, json!({"message": "Cortical area deleted", "modulators_without_driver": null}));
    println!("delete: {deleted}");
    assert!(brain.geometry().get(&new_id).is_none());
    brain.check_counts();
    let deleted = brain.delete_many(&[&ids[3], &ids[4], &ids[3]]).unwrap();
    assert_eq!(deleted, json!({"message": "Deleted 2 cortical areas", "cortical_ids": format!("{}, {}", ids[3], ids[4]), "modulators_without_driver": null}));
    println!("delete several: {deleted}");
    for id in [&ids[3], &ids[4]] {
        assert!(brain.geometry().get(id).is_none());
    }
    assert!(brain.mapping_pairs().iter().all(|[from, to]| ![&ids[3], &ids[4]].contains(&from) && ![&ids[3], &ids[4]].contains(&to)));
    assert_eq!(brain.region_areas(&layout.region).len(), 6 - 2);
    brain.check_counts();

    // The places in the visualization start at 0 and follow each other without gaps, in the order they have
    let (_, starts) = brain.visualization();
    let mut starts: Vec<u64> = starts.values().copied().collect();
    starts.sort();
    assert_eq!(starts.len(), brain.geometry().as_object().unwrap().len());
    assert_eq!(starts[0], 0);
    assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
    brain.stop();
}

#[test]
fn every_refused_call_changes_nothing_and_leaves_the_engine_bursting() {
    let (mut brain, layout) = brain();
    let ids: Vec<String> = layout.areas.iter().map(|(id, _)| text(id)).collect();
    let unknown = text(&common::real_brain::id::<feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect>(200, 0));
    brain.check_counts();
    let before = brain.dump(&[layout.region, layout.root]);
    let bursting = |brain: &mut RealBrain| assert!(brain.is_bursting() && !brain.is_paused(), "the engine does not burst");

    let named = |result: Result<serde_json::Value, serde_json::Value>| result.unwrap_err();
    let checks = vec![
        ("delete unknown", named(brain.delete(&unknown)), json!("CorticalAreaNotFound")),
        ("delete none", named(brain.delete_many(&[])), json!("InvalidInput")),
        ("delete with an unknown", named(brain.delete_many(&[&ids[0], &unknown])), json!("CorticalAreaNotFound")),
        ("resize unknown", named(brain.edit(&unknown, json!({"cortical_dimensions": [2, 2, 2]}))), json!("CorticalAreaNotFound")),
        ("resize to nothing", named(brain.edit(&ids[0], json!({"cortical_dimensions": [0, 2, 2]}))), json!("InvalidInput")),
        ("resize to too many", named(brain.edit(&ids[0], json!({"cortical_dimensions": [u32::MAX, u32::MAX, 3]}))), json!("InvalidInput")),
        ("resize to a fraction", named(brain.edit(&ids[0], json!({"cortical_dimensions": [1.5, 2, 2]}))), json!("InvalidInput")),
        ("resize to a negative", named(brain.edit(&ids[0], json!({"cortical_dimensions": {"x": -1, "y": 2, "z": 2}}))), json!("InvalidInput")),
        ("several neurons per voxel", named(brain.edit(&ids[0], json!({"cortical_dimensions": [3, 3, 3], "neurons_per_voxel": 2}))), json!("DensityNotSupported")),
        ("a neural value out of range with a resize", named(brain.edit(&ids[0], json!({"cortical_dimensions": [3, 3, 3], "neuron_fire_threshold": 1.0e300}))), json!("InvalidInput")),
        ("too large", named(brain.edit(&ids[0], json!({"cortical_dimensions": [2000, 2000, 1000]}))), json!("TooManySynapses")),
        ("create a large memory area", named(brain.create(&layout.region, [2, 1, 1], Some("MEMORY"))), json!("MemoryAreaHasNoDimensions")),
        ("create in the root", named(brain.create(&layout.root, [1, 1, 1], None)), json!("RegionNotAllowed")),
        ("create nothing", named(brain.create(&layout.region, [0, 1, 1], None)), json!("InvalidInput")),
    ];
    for (what, error, wanted) in checks {
        // A mapped area refuses a huge size by its synapses, an unmapped one by its memory. Both are refusals
        if what == "too large" {
            assert!(error == json!("TooManySynapses") || error.get("BrainTooLarge").is_some(), "{what}: {error}");
        } else {
            assert_eq!(error, wanted, "{what}");
        }
        assert_eq!(brain.dump(&[layout.region, layout.root]), before, "{what} changed the genome");
        bursting(&mut brain);
    }

    // An area with no mappings is refused by the memory the brain would need
    let created = brain.create(&layout.region, [1, 1, 1], None).unwrap();
    let alone = created["cortical_id"].as_str().unwrap().to_string();
    let before = brain.dump(&[layout.region, layout.root]);
    let error = brain.edit(&alone, json!({"cortical_dimensions": [2000, 2000, 1000]})).unwrap_err();
    let needs = error["BrainTooLarge"]["needs_mb"].as_u64().unwrap();
    let limit = error["BrainTooLarge"]["limit_mb"].as_u64().unwrap();
    println!("too large: {error}");
    assert_eq!(limit, 4096);
    assert!(needs > limit);
    assert_eq!(brain.dump(&[layout.region, layout.root]), before);
    bursting(&mut brain);
    brain.check_counts();
    brain.stop();
}
