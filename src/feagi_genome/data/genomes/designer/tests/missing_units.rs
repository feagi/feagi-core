//! The areas that a registration makes

use super::*;
use super::super::{owner_label, Registration};
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};
use crate::feagi_agent_loop::registration::test_uuid;

/// Two units of one area each
fn units() -> [CorticalUnitSpawnRequest; 2] {
    [
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared)).with_group(1),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)).with_group(1),
    ]
}

/// The designer without the counter of the visualization
fn contents(brain: &TestBrain) -> String {
    dump(&brain.designer).lines().filter(|line| !line.starts_with("counter ")).collect::<Vec<_>>().join("\n")
}

#[test]
fn new_areas_take_the_name_the_agent_gave_the_unit_and_others_keep_theirs() {
    use crate::feagi_genome::genome_worker::genome_server::unit_areas::UnitAreasQuestion;
    use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
    use crate::feagi_io_units::GivenName;
    let mut brain = TestBrain::new(genome().0);
    let units = [
        units()[0],
        units()[1],
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput)).with_group(1),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze)).with_group(1),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)).with_group(1),
    ];
    let given = |name: &str| Some(GivenName::new(name).unwrap());
    let make = |brain: &mut TestBrain, names: &[Option<GivenName>]| {
        let asked = Registration {
            owner: test_uuid("named"),
            label: owner_label("named"),
            units: &units,
            stimulated: &[],
            unit_names: names,
            ending: &[],
        };
        let made = block_on_thread(brain.designer.apply_registration(&asked)).unwrap().made;
        made.iter().map(|id| brain.designer.cortical_areas[id].0.metadata.name.clone()).collect::<Vec<_>>()
    };
    let names = make(&mut brain, &[given("Front eye"), None, given("Guitar"), given("Head"), given("Left arm")]);
    let automatic = units[1].check().unwrap().areas(0).next().unwrap().name().to_string();
    let expected = [
        "Front eye", &automatic, "Guitar (Notes)", "Guitar (Expression)", "Head-0", "Head-1", "Left arm-0", "Left arm-1", "Left arm Speed",
    ];
    assert_eq!(names, expected);

    let before = contents(&brain);
    assert!(make(&mut brain, &[given("Another")]).is_empty());
    assert_eq!(contents(&brain), before);
    brain.stop();

    let mut used = UnitAreasQuestion { unit_names: vec![given("Front eye")], ..UnitAreasQuestion::default() };
    used.recycle_self();
    assert!(used.unit_names.is_empty());
}
