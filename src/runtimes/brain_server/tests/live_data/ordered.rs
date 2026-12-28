//! Motor values burst by burst from a running brain. A count stands in for any output that moves nothing

use super::*;
use core::num::NonZeroUsize;
use crate::feagi_agent_loop::agent::OrderedMotors;

const CAPACITY: usize = 256;
/// Bursts looked at before and after each change of the value
const BURSTS: u32 = 100;

/// Gives the bursts that wait, and the number of those missing before each discontinuity
fn take(agent: &mut FeagiAgent, given: &mut Vec<(u32, f32, bool)>, missing: &mut Vec<u32>) {
    while let Some(next) = agent.next_ordered_motors() {
        match next {
            OrderedMotors::Burst(snapshot) => given.push((
                snapshot.report.burst,
                snapshot.motor_values(MOTOR, 0).unwrap()[0],
                snapshot.changed_channels(MOTOR).unwrap()[0],
            )),
            OrderedMotors::Discontinuity { bursts } => missing.push(bursts),
            other => panic!("{other:?}"),
        }
    }
}

fn ordered_agent(brain: SocketAddr, motor_rate_hz: Option<f32>) -> FeagiAgent {
    let mut agent = new_agent(brain, "ordered");
    agent.set_ordered_motors(NonZeroUsize::new(CAPACITY).unwrap()).unwrap();
    agent.set_motor_rate(motor_rate_hz);
    agent
}

#[test]
fn every_burst_of_an_on_off_and_on_value_is_given_in_order() {
    let address = free_address();
    let brain = start_brain(address);
    let mut agent = ordered_agent(address, None);
    let (mut given, mut missing) = (Vec::new(), Vec::new());
    // Bursts before any value: nothing fires, and each is given all the same
    for _ in 0..10 {
        next_burst(&mut agent);
        take(&mut agent, &mut given, &mut missing);
    }
    assert!(given.iter().all(|(_, value, changed)| *value == 0.0 && !changed), "{given:?}");
    let silent = given.len();

    for wanted in [1.0, 0.0, 1.0] {
        agent.set_sensor(PROXIMITY, 0, 0, &[wanted]).unwrap();
        agent.send_confirmed(LIMIT).unwrap();
        let arrived = (0..BURSTS).any(|_| {
            next_burst(&mut agent);
            take(&mut agent, &mut given, &mut missing);
            given.last().is_some_and(|(_, value, changed)| *value == wanted && *changed)
        });
        assert!(arrived, "{given:?}");
    }

    let mut values: Vec<f32> = given.iter().map(|(_, value, _)| *value).collect();
    values.dedup();
    println!(
        "{} bursts, {silent} before any value, values {values:?}, missing {missing:?}",
        given.len()
    );
    assert!(missing.is_empty(), "{missing:?}");
    assert!(given.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "{given:?}");
    assert_eq!(values, [0.0, 1.0, 0.0, 1.0]);

    agent.disconnect();
    stop_brain(brain);
}

/// A sixth of the burst rate
const REDUCED_RATE_HZ: f32 = (BURSTS_PER_SECOND / 6.0) as f32;
/// Longer than the brain frames that can wait take to arrive, so that newer ones are dropped
const STALL: Duration = Duration::from_secs(3);

#[test]
fn bursts_that_a_motor_rate_leaves_out_are_no_discontinuities() {
    let address = free_address();
    let brain = start_brain(address);
    let mut agent = ordered_agent(address, Some(REDUCED_RATE_HZ));
    let (mut given, mut missing) = (Vec::new(), Vec::new());
    for _ in 0..30 {
        next_burst(&mut agent);
        take(&mut agent, &mut given, &mut missing);
    }
    let numbers: Vec<u32> = given.iter().map(|(burst, ..)| *burst).collect();
    println!("given {numbers:?}, missing {missing:?}");
    let left_out: Vec<u32> = numbers.windows(2).map(|pair| pair[1] - pair[0] - 1).collect();
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(given.len(), 30);
    // Five of six bursts, give or take one for the rounding of the rate
    assert!(left_out.iter().all(|bursts| (4..=6).contains(bursts)), "{left_out:?}");

    agent.disconnect();
    stop_brain(brain);
}

#[test]
fn bursts_whose_frames_are_dropped_are_discontinuities_at_every_motor_rate() {
    for rate in [None, Some(REDUCED_RATE_HZ)] {
        let address = free_address();
        let brain = start_brain(address);
        let mut agent = ordered_agent(address, rate);
        let (mut given, mut missing) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            next_burst(&mut agent);
            take(&mut agent, &mut given, &mut missing);
        }
        assert!(missing.is_empty(), "{rate:?}: {missing:?}");

        // The program reads nothing for a while
        std::thread::sleep(STALL);
        // What waited too long counts first, then what was dropped, until values come again
        let had = given.len();
        let reported = (0..BURSTS).any(|_| {
            next_burst(&mut agent);
            take(&mut agent, &mut given, &mut missing);
            !missing.is_empty() && given.len() > had
        });
        println!("{rate:?}: missing {missing:?} after the stall");
        assert!(reported, "{rate:?}: no discontinuity");

        // And counts no more once it reads again
        let before = missing.len();
        for _ in 0..10 {
            next_burst(&mut agent);
            take(&mut agent, &mut given, &mut missing);
        }
        assert_eq!(missing.len(), before, "{rate:?}: {missing:?}");

        agent.disconnect();
        stop_brain(brain);
    }
}
