//! The areas of a body are made all or none, also when the engine refuses one of them

use super::*;
use crate::feagi_genome::basis::cortical_unit::{CreationFailure, CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};

/// Two units of one area each, so the first area fits and the second can be refused
fn units() -> [CorticalUnitSpawnRequest; 2] {
    [
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared)).with_group(1),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)).with_group(1),
    ]
}

fn make(brain: &mut TestBrain) -> Result<Vec<CorticalIdentifier>, NotMade> {
    block_on_thread(brain.designer.create_missing_unit_areas(&units(), &[], |_| true))
}

/// The designer without the counter of the visualization, which also an undone edit moves on
fn contents(brain: &TestBrain) -> String {
    dump(&brain.designer).lines().filter(|line| !line.starts_with("counter ")).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_refused_area_takes_the_ones_made_with_it_away_again() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let before = (contents(&brain), brain.engine_counts(), brain.engine_shape());

    brain.fates.send(Fate::RefuseAreaAddAfter(1)).unwrap();
    let refused = NotMade::Failed {
        unit: 1,
        area: 0,
        reason: CreationFailure::NotEnoughMemory { needed_mb: 1, limit_mb: 0 },
    };
    assert_eq!(make(&mut brain), Err(refused));
    assert!(!brain.designer.is_engine_damaged());
    assert_eq!((contents(&brain), brain.engine_counts(), brain.engine_shape()), before);
    brain.check_counts();

    assert_eq!(make(&mut brain).unwrap().len(), 2);
    brain.check_counts();
    brain.stop();
}

#[test]
fn an_area_that_cannot_be_taken_away_again_leaves_the_engine_damaged_and_says_so() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::RefuseAreaAddAfter(1)).unwrap();
    brain.fates.send(Fate::CorruptRemovalAfter(0)).unwrap();
    let damaged = NotMade::Failed {
        unit: 1,
        area: 0,
        reason: CreationFailure::EngineDamaged,
    };
    assert_eq!(make(&mut brain), Err(damaged));
    assert!(brain.designer.is_engine_damaged());
    assert!(matches!(make(&mut brain), Err(NotMade::Failed { reason: CreationFailure::EngineDamaged, .. })));
    brain.stop();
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
        let made = block_on_thread(brain.designer.create_missing_unit_areas(&units, names, |_| true)).unwrap();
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
