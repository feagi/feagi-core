#![cfg(feature = "std")]
//! `group_id` on `PUT cortical_area`: the area of a unit goes to another group, keeping its ID

use super::common;

use common::real_brain::{base_64, genome, unit_message, RealBrain};
use serde_json::{json, Value};

/// A brain with two motor areas of one unit, in groups 0 and 1, and a processing area
fn brain() -> (RealBrain, [String; 2], String) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    let mut brain = RealBrain::start(genome);
    let motors = [0, 1].map(|group| {
        let mut message = unit_message("omot", "OPU", 2, &[(0, 5)]);
        message.group_id = Some(group);
        brain.create_unit(message).unwrap()["cortical_id"].as_str().unwrap().to_string()
    });
    (brain, motors, base_64(&layout.areas[1].0).as_str().to_string())
}

fn group(brain: &mut RealBrain, id: &str) -> Value {
    brain.area_properties(id)["group_id"].clone()
}

#[test]
fn a_group_is_taken_as_a_number_float_or_text_and_the_id_stays() {
    let (mut brain, [first, _], _) = brain();
    for (written, read) in [(json!(2), 2), (json!(3.0), 3), (json!("4"), 4)] {
        let reply = brain.edit(&first, json!({"group_id": written})).unwrap();
        assert_eq!(
            reply["result"]["cortical_id"].as_str().or(reply["cortical_id"].as_str()),
            Some(first.as_str()),
            "{reply}"
        );
        assert_eq!(group(&mut brain, &first), json!(read));
    }
    brain.stop();
}

#[test]
fn a_refused_move_changes_nothing_and_a_swap_works() {
    let (mut brain, [first, second], other) = brain();
    let before = brain.area_properties(&first);
    assert_eq!(
        brain.edit(&first, json!({"group_id": 1, "cortical_name": "Moved"})).unwrap_err(),
        json!("GroupTaken")
    );
    assert_eq!(brain.edit(&other, json!({"group_id": 1})).unwrap_err(), json!("NotOfAUnit"));
    assert_eq!(brain.edit(&first, json!({"group_id": 70000})).unwrap_err(), json!("InvalidInput"));
    assert_eq!(brain.area_properties(&first), before);
    brain
        .edit_multi(json!({"cortical_id_list": [first, second], first.as_str(): {"group_id": 1}, second.as_str(): {"group_id": 0}}))
        .unwrap();
    assert_eq!((group(&mut brain, &first), group(&mut brain, &second)), (json!(1), json!(0)));
    assert_eq!(brain.edit_multi(json!({"cortical_id_list": []})).unwrap_err(), json!("InvalidInput"));
    brain.stop();
}
