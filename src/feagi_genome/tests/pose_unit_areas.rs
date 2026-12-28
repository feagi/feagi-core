#![cfg(feature = "std")]
//! A pose unit is given its areas as every other unit is, and its schema is part of which area is its own

use super::common;

use common::real_brain::{genome, RealBrain};
use common::FIQ;
use crate::basis::parallelism::block_on_thread;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{
    create_unit_areas_channels, AskingAgent, Changes, UnitAreasAnswer, UnitAreasAsker, UnitAreasError, UnitAreasQuestion, UnitAreasQuestionKind,
};
use crate::feagi_agent_loop::registration::test_uuid;
use crate::feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, PoseSchema, Unit};
use std::num::NonZeroU16;

const SCHEMAS: [PoseSchema; 8] = [
    PoseSchema::HumanBody,
    PoseSchema::HumanHand,
    PoseSchema::HumanFace,
    PoseSchema::Quadruped,
    PoseSchema::Avian,
    PoseSchema::Arthropod,
    PoseSchema::Object6DoF,
    PoseSchema::Custom,
];

fn pose(schema: PoseSchema, channels: u16) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation))
        .with_channels(NonZeroU16::new(channels).unwrap())
        .with_pose_schema(schema)
}

/// A brain without any area of a unit
fn start() -> (RealBrain, UnitAreasAsker<FIQ>) {
    let (_requester, mut responder) = create_unit_areas_channels();
    let asker = responder.add_asker();
    let (genome, _) = genome(1, 0, |_| 0);
    (RealBrain::start_with_unit_areas(genome, responder), asker)
}

fn find(asker: &mut UnitAreasAsker<FIQ>, number: u32, agent: &str, unit: CorticalUnitSpawnRequest, may_create: bool) -> UnitAreasAnswer<FIQ> {
    let question = UnitAreasQuestion {
        number,
        kind: UnitAreasQuestionKind::Find,
        units: vec![unit],
        agent: Some(AskingAgent {
            uuid: test_uuid(agent),
            name: None,
            changes: may_create.then(|| Changes { is_ready: true, ..Changes::default() }),
        }),
        ..UnitAreasQuestion::default()
    };
    block_on_thread(asker.make_request(question)).unwrap()
}

#[test]
fn every_schema_gets_an_area_only_when_areas_may_be_made_and_then_reuses_it() {
    for schema in SCHEMAS {
        let (brain, mut asker) = start();

        let denied = find(&mut asker, 1, "one", pose(schema, 1), false);
        assert_eq!(denied.refused, Some(UnitAreasError::AreaMissing { unit: 0, area: 0 }), "{schema:?}");
        assert!(denied.created.is_empty() && denied.areas.is_empty());

        let made = find(&mut asker, 2, "one", pose(schema, 1), true);
        assert_eq!(made.refused, None, "{schema:?}");
        assert_eq!(made.created.len(), 1);
        let size = pose(schema, 1).check().unwrap().areas(0).next().unwrap().size();
        assert_eq!(made.areas[0].size, size);

        // A motor may be read by any number, with or without the permission to make areas
        for (number, may_create) in [(3, false), (4, true)] {
            let reused = find(&mut asker, number, "one", pose(schema, 1), may_create);
            assert_eq!(reused.refused, None, "{schema:?}");
            assert!(reused.created.is_empty());
            assert!(reused.areas[0].engine_index == made.areas[0].engine_index);
        }
        brain.stop();
    }
}

#[test]
fn an_area_of_another_size_is_refused_and_never_replaced() {
    let (brain, mut asker) = start();
    let made = find(&mut asker, 1, "one", pose(PoseSchema::HumanBody, 1), true);
    assert_eq!(made.refused, None);

    for may_create in [false, true] {
        let refused = find(&mut asker, 2, "one", pose(PoseSchema::HumanBody, 2), may_create);
        assert_eq!(refused.refused, Some(UnitAreasError::SizeDiffers));
        assert!(refused.created.is_empty() && refused.areas.is_empty());
    }
    let kept = find(&mut asker, 3, "one", pose(PoseSchema::HumanBody, 1), false);
    assert_eq!(kept.areas[0].size, made.areas[0].size);
    brain.stop();
}

#[test]
fn custom_does_not_take_the_human_body_area_of_the_same_depth() {
    let (brain, mut asker) = start();
    let human = find(&mut asker, 1, "human", pose(PoseSchema::HumanBody, 1), true);
    assert_eq!(human.refused, None);

    let denied = find(&mut asker, 2, "human", pose(PoseSchema::Custom, 1), false);
    assert_eq!(denied.refused, Some(UnitAreasError::AreaMissing { unit: 0, area: 0 }));

    let custom = find(&mut asker, 3, "custom", pose(PoseSchema::Custom, 1), true);
    assert_eq!(custom.refused, None);
    assert_eq!(custom.created.len(), 1);
    assert!(custom.areas[0].engine_index != human.areas[0].engine_index);

    let reused = find(&mut asker, 5, "custom", pose(PoseSchema::Custom, 1), false);
    assert_eq!(reused.refused, None);
    assert!(reused.created.is_empty());
    assert!(reused.areas[0].engine_index == custom.areas[0].engine_index);

    let kept = find(&mut asker, 4, "human", pose(PoseSchema::HumanBody, 1), false);
    assert!(kept.areas[0].engine_index == human.areas[0].engine_index);
    brain.stop();
}

#[test]
fn a_pose_unit_of_changes_is_refused_as_its_kind_does_not_allow_it() {
    let (brain, mut asker) = start();
    let refused = find(&mut asker, 1, "one", pose(PoseSchema::Custom, 1).with_frames(Frames::Incremental), true);
    assert!(matches!(refused.refused, Some(UnitAreasError::UnitRefused { unit: 0, .. })), "{:?}", refused.refused);
    assert!(refused.created.is_empty());
    brain.stop();
}
