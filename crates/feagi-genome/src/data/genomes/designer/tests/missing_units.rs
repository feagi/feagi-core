//! The areas of a body are made all or none, also when the engine refuses one of them

use super::*;
use crate::basis::cortical_unit::{CreationFailure, CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};
use crate::genome_worker::genome_server::unit_areas::{create_unit_areas_channels, RestRefusal, RestRegistrationLimits};

/// Two units of one area each, so the first area fits and the second can be refused
fn units() -> [CorticalUnitSpawnRequest; 2] {
    [
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared)).with_group(1),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)).with_group(1),
    ]
}

fn make(brain: &mut TestBrain) -> Result<Vec<CorticalIdentifier>, NotMade> {
    block_on_thread(brain.designer.create_missing_unit_areas(&units(), |_| true))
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

/// Over REST, the registration is passed on after the areas are made, so there has to be room before anything is made
#[test]
fn a_rest_registration_that_cannot_be_passed_on_makes_nothing() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let (_requester, mut responder) = create_unit_areas_channels::<F>();
    responder.allow_rest_registrations(RestRegistrationLimits {
        creates_missing_areas: true,
        max_areas: 8,
        max_voxels: 100_000,
    });
    while responder.stimulate(Default::default()) {}
    let before = contents(&brain);

    let refused = block_on_thread(responder.register_by_rest(&mut brain.designer, "agent", &units(), None, None));
    assert!(matches!(refused, Err(RestRefusal::Busy)), "{refused:?}");
    assert_eq!(contents(&brain), before);
    brain.stop();
}
