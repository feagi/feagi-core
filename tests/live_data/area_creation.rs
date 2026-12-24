//! An agent that registers gets the areas the genome lacks, all of them or none

use super::*;
use feagi_genome::basis::cortical_unit::{MotorUnit, SensorUnit};

struct Brain {
    zenoh: SocketAddr,
    worker: DesignerBrainServerWorker,
}

impl Brain {
    fn start() -> Self {
        let zenoh = free_address();
        let genome = sensor_to_motor_genome(BURSTS_PER_SECOND);
        let worker = start_brain_that(zenoh, free_address(), genome, true);
        Self { zenoh, worker }
    }
}

fn infrared() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared))
}

#[test]
fn missing_areas_are_made_once() {
    let brain = Brain::start();
    let units = [proximity(), infrared(), servo().with_group(1)];
    let first = connection(brain.zenoh, "first", &units).unwrap();
    let accepted = first.registration();
    // All but the one of the proximity sensor, which the genome has
    let missing = (0u8..).zip(&accepted.areas).filter(|(_, area)| area.unit != 0).map(|(place, _)| place);
    let made: Vec<u8> = accepted.created.iter().map(|(place, _)| *place).collect();
    assert_eq!(made, missing.collect::<Vec<_>>());
    assert_eq!(accepted.created_area_names(&units).count(), made.len());
    first.close();

    let again = connection(brain.zenoh, "again", &units).unwrap();
    assert!(again.registration().created.is_empty());
    again.close();
    stop_brain(brain.worker);
}

#[test]
fn nothing_is_made_for_a_registration_that_is_refused() {
    let brain = Brain::start();
    let refused = |units: &[CorticalUnitSpawnRequest]| match connection(brain.zenoh, "refused", units) {
        Err(ConnectionError::Refused(refusal)) => refusal,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("accepted"),
    };
    let feeds = connection(brain.zenoh, "feeds", &[proximity()]).unwrap();
    assert!(matches!(refused(&[infrared(), proximity()]), RegistrationRefusal::SensorInUse { unit: 1, .. }));
    let shorter = proximity().with_channel_size(0, [1, 1, 10]).unwrap();
    assert!(matches!(refused(&[infrared(), shorter]), RegistrationRefusal::SizeDiffers(_)));
    // Had one of the refused made it, it would not be listed here
    let after = connection(brain.zenoh, "after", &[infrared()]).unwrap();
    assert_eq!(after.registration().created.len(), 1);
    after.close();
    feeds.close();
    stop_brain(brain.worker);
}

/// An agent waits some seconds for its answer, so the pause for many areas has to fit in that
#[test]
fn many_areas_are_made_within_the_wait_of_an_agent() {
    let brain = Brain::start();
    let units: Vec<_> = (1..=16)
        .flat_map(|group| {
            [
                infrared().with_group(group),
                CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)).with_group(group),
            ]
        })
        .collect();
    let start = Instant::now();
    let many = connection(brain.zenoh, "many", &units).unwrap();
    println!("{} areas made in {:?}", many.registration().created.len(), start.elapsed());
    assert_eq!(many.registration().created.len(), 32);
    many.close();
    stop_brain(brain.worker);
}
