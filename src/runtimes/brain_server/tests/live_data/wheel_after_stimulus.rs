//! A wheel reads 0 about half a second after its last command. Nothing is connected to the motor areas, so only voxels
//! stimulated by hand drive them. A muscle is the control

use super::genome::{connected_builder, DEPTH};
use super::manual_stimulation::call;
use super::*;
use crate::feagi_genome::basis::cortical_unit::MotorUnit;
use serde::{Deserialize, Serialize};

const WHEEL: usize = 0;
const MUSCLE: usize = 1;
/// Half of the highest speed, at the depth of 9 a rotary motor has by default
const HALF_SPEED: u32 = 2;
const MUSCLE_Z: u32 = 25;
/// A longer time between two bursts read is a stall of a busy computer
const STALL: Duration = Duration::from_millis(200);

#[derive(Serialize)]
struct Stimulation {
    stimulation_payload: HashMap<String, [[u32; 3]; 1]>,
}

#[derive(Serialize)]
struct Control {
    action: &'static str,
}

#[derive(Deserialize)]
struct Reply {
    success: bool,
}

struct Body {
    agent: FeagiAgent,
    /// A second agent, which reads the wheel's brain frames as they come
    watcher: Connection,
    /// When the wheel's area last fired, by those frames
    fired: Option<Instant>,
    rest: SocketAddr,
    ids: Vec<String>,
}

impl Body {
    fn burst(&mut self) {
        next_burst(&mut self.agent);
        while let Ok(Some(fired)) = self.watcher.read_next(|_, mut areas| areas.next().is_some()) {
            if fired {
                self.fired = Some(Instant::now());
            }
        }
    }

    fn value(&self, unit: usize) -> Option<f32> {
        self.agent.motor_values(unit, 0).map(|values| values[0])
    }

    fn post<T: Serialize>(&self, path: &str, body: &T) {
        let (status, reply) = call(self.rest, path, &serde_json::to_value(body).expect("JSON"));
        assert_eq!(status, 200, "{reply}");
        if let Ok(reply) = serde_json::from_value::<Reply>(reply) {
            assert!(reply.success);
        }
    }

    /// Allows motion and stimulates half speed, and the muscle, until both are read
    fn drive(&mut self) {
        self.fired = None;
        let start = Instant::now();
        let is_driven = |body: &Self| body.fired.is_some() && body.value(WHEEL).is_some_and(|wheel| wheel != 0.0) && body.value(MUSCLE) > Some(0.0);
        allowed_burst(&mut self.agent);
        while !is_driven(self) {
            if !self.agent.may_move() {
                allowed_burst(&mut self.agent);
            }
            assert!(start.elapsed() < LIMIT, "wheel {:?}, muscle {:?}", self.value(WHEEL), self.value(MUSCLE));
            for (unit, z) in [(WHEEL, HALF_SPEED), (MUSCLE, MUSCLE_Z)] {
                let stimulation_payload = HashMap::from([(self.ids[unit].clone(), [[0, 0, z]])]);
                self.post("/v1/agent/manual_stimulation", &Stimulation { stimulation_payload });
            }
            self.burst();
        }
    }

    /// Drives, then stimulates nothing more: the speed is held and then 0. False, to repeat the round, if the permission
    /// was lost or the program stalled. The unit tests hold the exact times
    fn stops_after_its_last_command(&mut self) -> bool {
        self.drive();
        let (mut was_held, mut last_look) = (false, Instant::now());
        let start = Instant::now();
        loop {
            self.burst();
            let gap = core::mem::replace(&mut last_look, Instant::now()).elapsed();
            let since = self.fired.expect("it fired").elapsed();
            let wheel = self.value(WHEEL);
            if wheel.is_none() || gap > STALL {
                return false;
            }
            if wheel == Some(0.0) {
                // 0 at the first look: the program stalled while it was driven
                if was_held {
                    println!("held, then 0 after {since:?}");
                    assert!(since < Duration::from_millis(1500), "{since:?}");
                }
                return was_held;
            }
            was_held = true;
            assert!(start.elapsed() < Duration::from_secs(3), "the wheel still reads {wheel:?}");
        }
    }
}

#[test]
fn a_wheel_stops_when_its_stimulation_ends() {
    run(None);
}

#[test]
fn a_wheel_with_a_stop_timer_stops_when_its_stimulation_ends() {
    run(Some(Duration::from_millis(450)));
}

/// The first burst after a gap. With a stop timer the wheel gives nothing until motion is allowed again
fn go_on(body: &mut Body, has_stop_timer: bool) {
    if has_stop_timer {
        assert_eq!(body.value(WHEEL), None);
        allowed_burst(&mut body.agent);
    } else {
        next_burst(&mut body.agent);
    }
    assert_eq!(body.value(WHEEL), Some(0.0));
}

fn run(stop_timer: Option<Duration>) {
    let (zenoh, rest) = (free_address(), free_address());
    let muscle = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Muscle))
        .with_channel_size(0, [1, 1, DEPTH])
        .expect("a muscle has an area 0");
    let units = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)), muscle];
    let (builder, ids) = connected_builder(BURSTS_PER_SECOND, &units, &[]);
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let brain = start_brain_with_genome(zenoh, rest, genome);
    let mut agent = FeagiAgent::new(network(zenoh), test_uuid("wheel"), id("wheel"), &units, SafeStop::LeftToController).unwrap();
    if let Some(after) = stop_timer {
        agent.stop_without_brain(after).expect("a stop time");
    }
    let watcher = connection(zenoh, "watches", &units[..1]).unwrap();
    let ids = ids.iter().map(|id| id.to_base_64().to_string()).collect();
    let mut body = Body {
        agent,
        watcher,
        fired: None,
        rest,
        ids,
    };

    // A round in which the computer stalled says nothing, and is repeated
    let start = Instant::now();
    assert!(
        (0..3).any(|_| body.stops_after_its_last_command()),
        "stalled in every round, for {:?}",
        start.elapsed()
    );
    assert_eq!(body.value(MUSCLE), Some(0.0), "control: a muscle goes slack");

    // No old speed comes back after a pause
    body.drive();
    body.post("/v1/burst_engine/control", &Control { action: "pause" });
    let start = Instant::now();
    while body.agent.may_move() {
        assert!(start.elapsed() < LIMIT);
        body.agent.next_event(Duration::from_millis(5));
    }
    assert_eq!(body.value(WHEEL), None);
    body.post("/v1/burst_engine/control", &Control { action: "resume" });
    go_on(&mut body, stop_timer.is_some());

    // The same after the program didn't look
    body.drive();
    std::thread::sleep(Duration::from_millis(1500));
    go_on(&mut body, stop_timer.is_some());

    body.watcher.close();
    body.agent.disconnect();
    stop_brain(brain);
}
