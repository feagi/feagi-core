//! Where new areas go when their position is taken

#![cfg(feature = "std")]

mod common;

use common::real_brain::{base_64, genome, unit_message, Layout, RealBrain};
use feagi_basis::parallelism::block_on_thread;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use serde_json::{json, Value};
use std::collections::HashSet;

fn create(brain: &mut RealBrain, layout: &Layout, width: u32, at: [i32; 3]) -> String {
    let request = CorticalAreaRequests::CreateCustomCorticalArea(CreateCustomCorticalAreaFeagiRequestMessage { change_agent_id: None,
        cortical_name: "Placed".to_string(),
        cortical_dimensions: [width, 1, 1],
        coordinates_3d: at,
        coordinates_2d: None,
        brain_region_id: layout.region.to_uuid_string(),
        cortical_sub_group: None,
        sub_group_id: None,
        cortical_group: None,
        psp_uniform_distribution: None,
        neuron_psp_uniform_distribution: None,
    });
    let CorticalAreaResponses::CreateCustomCorticalArea(result) = block_on_thread(brain.requesters.cortical_area.make_request(request)).unwrap()
    else {
        panic!("wrong response")
    };
    result.unwrap().cortical_id.as_str().to_string()
}

fn position(brain: &mut RealBrain, id: &str) -> Value {
    brain.area_properties(id)["coordinates_3d"].clone()
}

fn assert_no_two_share_a_position(brain: &mut RealBrain, ids: &[String]) {
    let positions: HashSet<String> = ids.iter().map(|id| position(brain, id).to_string()).collect();
    assert_eq!(positions.len(), ids.len(), "{positions:?}");
}

#[test]
fn a_new_area_on_a_taken_position_moves_along_x() {
    let (genome, layout) = genome(1, 0, |_| 0);
    let mut brain = RealBrain::start(genome);

    let wide = [(); 2].map(|()| create(&mut brain, &layout, 10, [0, 500, 0]));
    assert_eq!(
        wide.each_ref().map(|id| position(&mut brain, id)),
        [json!([0, 500, 0]), json!([12, 500, 0])]
    );
    let narrow = [(); 2].map(|()| create(&mut brain, &layout, 1, [0, 600, 0]));
    assert_eq!(
        narrow.each_ref().map(|id| position(&mut brain, id)),
        [json!([0, 600, 0]), json!([2, 600, 0])]
    );

    // A clone onto its source
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let at = position(&mut brain, &source);
    let request = CorticalAreaRequests::CreateClone(
        feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::CreateCloneFeagiRequestMessage { change_agent_id: None,
            source_area_id: source.parse().unwrap(),
            new_name: "Copy".to_string(),
            coordinates_3d: serde_json::from_value(at.clone()).unwrap(),
            coordinates_2d: [0, 0],
            parent_region_id: None,
            clone_cortical_mapping: false,
        },
    );
    let CorticalAreaResponses::CreateClone(result) = block_on_thread(brain.requesters.cortical_area.make_request(request)).unwrap() else {
        panic!("wrong response")
    };
    assert_ne!(position(&mut brain, &result.unwrap().new_area_id), at);
    brain.stop();
}

#[test]
fn the_areas_of_units_share_no_position_and_a_resized_one_keeps_its_place() {
    let (genome, _) = genome(1, 0, |_| 0);
    let mut brain = RealBrain::start(genome);
    // Area 1 of the unit has incremental frames
    let servo = |group, channels, coding: u16| {
        let mut message = unit_message("opse", "OPU", channels, &[(0, coding), (1, coding | 1 << 8), (2, coding)]);
        message.unit_id = Some(group);
        message
    };
    let add = |brain: &mut RealBrain, message, made: &mut Vec<String>| {
        let reply = brain.create_unit(message).unwrap();
        made.extend(
            reply["areas"]
                .as_array()
                .unwrap()
                .iter()
                .map(|area| area["cortical_id"].as_str().unwrap().to_string()),
        );
    };
    let mut made: Vec<String> = Vec::new();
    // Two groups, then the same unit, group and size with fractional coding, which is another unit
    for (group, coding) in [(0, 1), (1, 1), (0, 1 | 1 << 9)] {
        add(&mut brain, servo(group, 2, coding), &mut made);
    }
    assert_eq!(made.len(), 9);
    assert_no_two_share_a_position(&mut brain, &made);

    let positions = |brain: &mut RealBrain| made.iter().map(|id| position(brain, id)).collect::<Vec<Value>>();
    let before = positions(&mut brain);
    brain.create_unit(servo(0, 5, 1)).unwrap();
    assert_eq!(positions(&mut brain), before);
    brain.stop();
}
