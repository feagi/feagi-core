//! The schema of a pose is part of which area it is: two schemas of the same group and depth never share one

use super::*;
use super::super::area_locks::Brain;
use super::super::genome::connected_genome;
use crate::io_units::PoseSchema;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;
use serde_json::{Map, Value};

const GEOMETRY: &str = "/v1/cortical_area/cortical_area/geometry";

fn pose(schema: PoseSchema) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation)).with_pose_schema(schema)
}

fn size_of(request: CorticalUnitSpawnRequest) -> [u32; 3] {
    request.check().expect("a valid request").areas(0).next().expect("one area").size()
}

/// Both schemas have 17 joints, so only the schema tells them apart
fn assert_same_depth() {
    assert_eq!(size_of(pose(PoseSchema::HumanBody)), size_of(pose(PoseSchema::Custom)));
}

/// Every area of the brain by its ID
fn areas(rest: SocketAddr) -> Map<String, Value> {
    let (status, body) = call(rest, "GET", GEOMETRY, None);
    assert_eq!(status, 200, "{body}");
    serde_json::from_value(body).expect("areas by ID")
}

/// The same for a brain that keeps its REST address to itself
fn areas_of(brain: &Brain) -> Map<String, Value> {
    let (status, body) = brain.call("GET", GEOMETRY, "");
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).expect("areas by ID")
}

/// The ID of the area a schema resolves to, as told by the refusal of a size that the area does not have
fn resolved_id(zenoh: SocketAddr, schema: PoseSchema) -> CorticalIdBytes {
    let [width, height, depth] = size_of(pose(schema));
    let other_size = pose(schema).with_channel_size(0, [width, height, depth - 1]).expect("area 0");
    match connection(zenoh, "probe", &[other_size]) {
        Err(ConnectionError::Refused(RegistrationRefusal::SizeDiffers(conflicts))) => {
            assert_eq!(conflicts.0.len(), 1, "{conflicts:?}");
            conflicts.0[0].cortical_id
        }
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted a size the area does not have"),
    }
}

/// Registers a schema that has its area already
fn assert_reused(zenoh: SocketAddr, schema: PoseSchema) {
    let agent = connection(zenoh, "reuses", &[pose(schema)]).unwrap();
    assert!(agent.registration().created.is_empty(), "{schema:?}");
    assert_eq!(agent.registration().areas[0].size, size_of(pose(schema)));
    agent.close();
}

#[test]
fn each_pose_schema_gets_an_area_of_its_own() {
    assert_same_depth();
    let (zenoh, rest) = (free_address(), free_address());
    let worker = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), true);
    let mut known = areas(rest);
    let mut made = Vec::new();

    for schema in [PoseSchema::HumanBody, PoseSchema::Custom] {
        let agent = connection(zenoh, "makes", &[pose(schema)]).unwrap();
        assert_eq!(agent.registration().created.len(), 1, "{schema:?}");
        assert_eq!(agent.registration().areas[0].size, size_of(pose(schema)));
        made.push(agent.registration().created[0].1);
        agent.close();

        let now = areas(rest);
        assert_eq!(now.len(), known.len() + 1, "{schema:?}");
        for (id, area) in &known {
            assert_eq!(now.get(id), Some(area), "{schema:?} changed an area that was there");
        }
        known = now;
    }
    assert_ne!(made[0], made[1]);

    for (schema, id) in [PoseSchema::HumanBody, PoseSchema::Custom].into_iter().zip(made) {
        assert_reused(zenoh, schema);
        assert_eq!(resolved_id(zenoh, schema), id, "{schema:?}");
    }
    assert_eq!(areas(rest), known);
    stop_brain(worker);
}

#[test]
fn without_creation_a_pose_schema_is_not_given_the_area_of_another() {
    assert_same_depth();
    for (there, asked) in [(PoseSchema::HumanBody, PoseSchema::Custom), (PoseSchema::Custom, PoseSchema::HumanBody)] {
        let genome = connected_genome(BURSTS_PER_SECOND, &[proximity(), count_motor(), pose(there)], &[(0, 1)]);
        let brain = Brain::start_with_genome(genome);
        assert_reused(brain.zenoh, there);
        let before = areas_of(&brain);
        let id = resolved_id(brain.zenoh, there);

        match connection(brain.zenoh, "refused", &[pose(asked)]) {
            Err(ConnectionError::Refused(refusal)) => {
                assert_eq!(refusal, RegistrationRefusal::AreaMissing { unit: 0, area: 0 }, "{asked:?}");
            }
            Err(other) => panic!("{other}"),
            Ok(_) => panic!("{asked:?} was given the area of {there:?}"),
        }

        assert_eq!(areas_of(&brain), before, "{asked:?} refused");
        assert_reused(brain.zenoh, there);
        assert_eq!(resolved_id(brain.zenoh, there), id);
        brain.stop();
    }
}
