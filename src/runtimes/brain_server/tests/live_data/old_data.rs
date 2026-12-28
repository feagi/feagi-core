//! Data that is too old doesn't reach the brain

use super::manual_stimulation::call;
use super::*;

/// The newest report that arrives within `wait`, and the first refusal in that time
fn bursts_for(agent: &mut FeagiAgent, wait: Duration) -> (Vec<BurstReport>, Vec<f32>) {
    let end = Instant::now() + wait;
    let (mut reports, mut motor) = (Vec::new(), Vec::new());
    while Instant::now() < end {
        match agent.next_event(Duration::from_millis(5)) {
            AgentEvent::Burst(report) => {
                reports.push(report);
                motor.push(motor_value(agent, MOTOR));
            }
            AgentEvent::Lost(reason) => panic!("lost the brain: {reason:?}"),
            _ => {}
        }
    }
    (reports, motor)
}

#[test]
fn a_value_set_during_a_pause_does_not_reach_the_brain_after_it() {
    let address = free_address();
    let rest = free_address();
    let brain = start_brain_with_rest(address, rest);
    let mut agent = new_agent(address, "paused");
    next_burst(&mut agent);
    assert_eq!(call(rest, "/v1/burst_engine/hold", &serde_json::Value::Null).0, 200);
    while !matches!(agent.next_event(LIMIT), AgentEvent::Paused) {}
    agent.set_sensor(PROXIMITY, 0, 0, &[1.0]).expect("a value");
    agent.send().expect("connected");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(call(rest, "/v1/burst_engine/resume", &serde_json::Value::Null).0, 200);
    let (reports, motor) = bursts_for(&mut agent, Duration::from_millis(600));
    assert!(reports.len() > 5, "bursts run again: {}", reports.len());
    assert!(motor.iter().all(|value| *value == 0.0), "the old value moved the motor: {motor:?}");
    agent.disconnect();
    stop_brain(brain);
}

/// A program that reads seldom is not turned away: a send waits for the brain's time first
#[test]
fn a_program_that_reads_seldom_is_not_refused() {
    let address = free_address();
    let brain = start_brain(address);
    let mut agent = new_agent(address, "seldom");
    next_burst(&mut agent);
    // Longer than the frames that can wait cover
    std::thread::sleep(Duration::from_secs(4));
    agent.set_sensor(PROXIMITY, 0, 0, &[1.0]).expect("a value");
    let report = agent.send_confirmed(LIMIT).expect("confirmed");
    assert!(report.newest_sensor_frame.is_some());
    let (reports, _) = bursts_for(&mut agent, Duration::from_millis(200));
    assert!(reports.iter().all(|report| report.refused.is_none()), "{:?}", reports.last());
    agent.disconnect();
    stop_brain(brain);
}

/// The brain says how late it is although no burst runs soon, and a value waiting for that burst is still taken
#[test]
fn a_slow_brain_sends_the_time_between_its_bursts() {
    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), sensor_to_motor_genome(1.0));
    let units = [proximity()];
    let connection = connection(address, "slow", &units).expect("registered");
    let start = connection.brain_time_ms();
    let mut seen = Vec::new();
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_millis(600) {
        connection.read_next(|_, _| ()).expect("connected");
        if seen.last() != Some(&connection.brain_time_ms()) {
            seen.push(connection.brain_time_ms());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(seen.len() >= 4, "{seen:?} from {start}");
    connection.close();
    stop_brain(brain);
}

/// The brain of [`an_old_value_does_not_reach_a_brain_that_was_frozen`], in a process of its own. Does nothing in a
/// normal run
#[cfg(unix)]
#[test]
fn serve_a_brain_to_freeze() {
    let Ok(address) = std::env::var("FEAGI_TEST_BRAIN") else { return };
    let _brain = start_brain(address.parse().expect("an address"));
    std::thread::sleep(Duration::from_secs(60));
}

/// The motor area of each brain frame that arrives within `wait` and has something in it
#[cfg(unix)]
fn fired_within(connection: &Connection, number: u16, wait: Duration) -> Vec<Vec<(u32, f32)>> {
    let start = Instant::now();
    let mut fired = Vec::new();
    while start.elapsed() < wait {
        let area = connection.read_next(|_, mut areas| areas.find(|area| area.number == number).map(|area| area.voxels().collect()));
        fired.extend(area.expect("connected").flatten());
        std::thread::sleep(Duration::from_millis(1));
    }
    fired
}

/// The whole brain stands still while a value arrives, and another session of the agent comes after it
#[cfg(unix)]
#[test]
fn an_old_value_does_not_reach_a_brain_that_was_frozen() {
    use std::process::{Command, Stdio};

    let address = free_address();
    let mut brain = child_test(module_path!(), "serve_a_brain_to_freeze")
        .env("FEAGI_TEST_BRAIN", address.to_string())
        .stdout(Stdio::null())
        .spawn()
        .expect("a brain");
    let id = brain.id().to_string();
    let signal = |name: &str| assert!(Command::new("kill").args([name, &id]).status().expect("kill").success());
    std::thread::sleep(Duration::from_millis(1500));

    let units = [proximity(), count_motor()];
    let first = connection(address, "frozen", &units).expect("registered");
    let areas = &first.registration().areas;
    let number_of = |unit: u8| areas.iter().position(|area| area.unit == unit).expect("the unit") as u16;
    let (sensor, motor) = (number_of(0), number_of(1));
    first.send_sensor_frame(&sensor_frame(&first, 1, sensor, 2));
    assert!(
        !fired_within(&first, motor, Duration::from_millis(300)).is_empty(),
        "a new value moves the motor"
    );

    let waiting = sensor_frame(&first, 2, sensor, 7);
    signal("-STOP");
    first.send_sensor_frame(&waiting);
    // Another program of this agent is let in only once the first left
    first.close();
    std::thread::sleep(Duration::from_secs(1));
    let thawed = id.clone();
    let thaw = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        Command::new("kill").args(["-CONT", &thawed]).status().expect("kill")
    });
    let second = connection_once_free(address, "frozen", &units);
    assert!(thaw.join().expect("no panic").success());
    let second = second.expect("registered again");
    let fired = fired_within(&second, motor, Duration::from_millis(300));
    second.send_sensor_frame(&sensor_frame(&second, 1, sensor, 4));
    let fired_after_new = fired_within(&second, motor, Duration::from_millis(500));
    brain.kill().expect("the brain ends");
    let _ = brain.wait();
    assert!(fired.is_empty(), "the old value moved the motor: {fired:?}");
    assert!(!fired_after_new.is_empty(), "a new value moves it again");
}

#[test]
fn waiting_for_a_value_that_was_never_set_does_not_call_it_too_old() {
    let address = free_address();
    let brain = start_brain(address);
    let mut agent = new_agent(address, "nothing");
    next_burst(&mut agent);
    assert_eq!(
        agent.send_confirmed(Duration::from_millis(500)).map(|_| ()),
        Err(crate::feagi_agent_loop::agent::NotConfirmed::NothingNew)
    );
    agent.disconnect();
    stop_brain(brain);
}
