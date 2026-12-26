//! Limits motor commands between a burst and a read: a speed limit, and a hold for a joint that is stuck. No
//! clock, logging or heap: the caller passes the time since any fixed start and owns one [`Slot`] per servo and per
//! axis of a pointer
//!
//! **Temporary.** This module, and the agent calls that use it, will be removed and replaced by pipeline stages.
//! Add nothing here that a pipeline stage does

use core::time::Duration;

/// The largest move in a quarter of a second, as a fraction of the range, without a declared top speed. For robots whose top speed is not known
pub const DEFAULT_MAX_MOVE: f32 = 0.10;
/// The highest top speed that can be declared, in ranges per second
const MOST_DECLARED_SPEED: f32 = 20.0;
/// A joint that made no progress for this long is stuck, and is then held
const STUCK_AFTER: Duration = Duration::from_millis(300);
/// A joint this close to the last value given is there, as a fraction of the range
const THERE: f32 = 0.01;
/// A stuck joint is only held if it is further than this from the last value given: one that a load bends a
/// little is not stuck. One blocked closer than this keeps being pushed
const STUCK_BEYOND: f32 = 0.10;
/// A held servo takes a reported position after this time
const HELD_FOR: Duration = Duration::from_millis(250);
/// No quarter second holds more movement than the limit
const LIMIT_WINDOW: Duration = Duration::from_millis(250);
/// The most time one read counts. A longer pause is not saved up, so the first read after it can't jump
const COUNTED: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Absolute(f32),
    Step(f32),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Slot {
    top_speed: Option<f32>,
    /// Where the commands have put a servo. None while it is held
    position: Option<f32>,
    /// The last value given, or the position that was set
    given: Option<f32>,
    given_at: Option<Duration>,
    target: Option<f32>,
    /// How far the joint has got towards the value given, when it got there, and whether that way is up
    progress: Option<(f32, Duration, bool)>,
    /// When the value given last changed
    changed_at: Option<Duration>,
    held_since: Option<Duration>,
    /// Where a stuck joint was found: given while it is held, so that the servo is not left pushing
    rest: Option<f32>,
    /// If a command came since [`MotorGate::end_moves`], a clear or a start position. Nothing moves by itself: without
    /// one a read gives nothing, and the position is what was reported last
    commanded: bool,
}

impl Slot {
    pub fn new() -> Self {
        Self {
            top_speed: None,
            position: None,
            given: None,
            given_at: None,
            target: None,
            progress: None,
            changed_at: None,
            held_since: None,
            rest: None,
            commanded: false,
        }
    }

    fn limit(&self, max_move: f32) -> f32 {
        self.top_speed.map_or(max_move, |speed| speed * LIMIT_WINDOW.as_secs_f32())
    }

    fn hold(&mut self, position: f32, now: Duration) {
        (self.position, self.target, self.rest) = (None, None, Some(position));
        self.held_since = Some(now);
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Absolute(value) if is_position(value) => {
                // Not kept while held: it would be old by the time a position is known
                if self.position.is_some() {
                    (self.position, self.target) = (self.given, Some(value));
                    self.commanded = true;
                }
            }
            // A step of 0, as from two pushes that cancel out, is no command
            Command::Step(step) if step.is_finite() && step != 0.0 => {
                if let Some(position) = self.position {
                    // The newest command counts
                    self.target = None;
                    self.position = Some((position + step).clamp(0.0, 1.0));
                    self.commanded = true;
                }
            }
            // No number, a target outside of the range, or a command the motor can't take: nothing moves on it
            _ => {}
        }
    }

    /// How far this read may move: the time since the last value, at the limit per `LIMIT_WINDOW + COUNTED`
    fn allowance(&self, limit: f32, now: Duration) -> f32 {
        let counted = self.given_at.map_or(COUNTED, |at| now.saturating_sub(at).min(COUNTED));
        limit * (counted.as_secs_f32() / (LIMIT_WINDOW + COUNTED).as_secs_f32())
    }

    /// Whether the joint, reported at `position`, stopped on its way to the last value given
    fn is_stuck(&mut self, position: f32, now: Duration) -> bool {
        let Some(given) = self.given else { return false };
        // There: nothing to make progress on
        if (given - position).abs() <= THERE {
            self.progress = None;
            return false;
        }
        let up = given > position;
        // Any reading further than all before it counts, however little, so that a slow joint is not taken for a stuck
        // one. Jitter makes a few such readings and then no more
        match self.progress {
            Some((best, since, was_up)) if was_up == up && if up { position <= best } else { position >= best } => {
                (given - position).abs() > STUCK_BEYOND && now.saturating_sub(since) >= STUCK_AFTER
            }
            _ => {
                self.progress = Some((position, now, up));
                false
            }
        }
    }

    /// The next value of a servo at `position`: towards its target, or where the steps have put it
    fn advance(&mut self, position: f32, limit: f32, now: Duration) -> f32 {
        let from = self.given.unwrap_or(position);
        let goal = self.target.unwrap_or(position);
        let next = toward(from, goal, self.allowance(limit, now));
        if next != from {
            // After standing still, the time the joint stood does not count against it
            if self.changed_at.is_none_or(|at| now.saturating_sub(at) >= STUCK_AFTER) {
                self.progress = None;
            }
            self.changed_at = Some(now);
        }
        // A step too small to change the number must not use up the time
        if next != from || next == goal {
            self.given_at = Some(now);
        }
        // Steps that did not fit are dropped for good
        (self.position, self.given) = (Some(next), Some(next));
        next
    }

    fn set_position(&mut self, position: f32) {
        (self.position, self.given) = (Some(position), Some(position));
        (self.target, self.progress, self.changed_at, self.held_since, self.rest) = (None, None, None, None, None);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum MotorGateError {
    #[error("The top speed must be more than 0 and at most {highest} times the joint's full range per second")]
    TopSpeedRefused { highest: f32 },
    #[error("There is no servo with this unit and channel number")]
    NoSuchMotor,
    #[error("The position must be from 0 to 1, as a part of the joint's range. It is not an angle")]
    NotAPosition,
    #[error("That pointer axis doesn't exist. Check which unit, channel and axis you asked for.")]
    NoSuchPointerAxis,
    #[error("A pointer axis position is out of range. Use a value from {lowest} to 1: a share of the axis range, not metres or degrees.")]
    NotAPointerPosition { lowest: i8 },
}

/// `from`, moved by at most `step` towards `goal`
fn toward(from: f32, goal: f32, step: f32) -> f32 {
    if (goal - from).abs() <= step {
        goal
    } else {
        from + step.copysign(goal - from)
    }
}

fn is_position(value: f32) -> bool {
    (0.0..=1.0).contains(&value)
}

pub struct MotorGate<S> {
    slots: S,
}

impl<S> MotorGate<S>
where
    S: AsRef<[Slot]> + AsMut<[Slot]>,
{
    pub fn new(slots: S) -> Self {
        Self { slots }
    }

    /// `per_second` is the joint's real top speed as a fraction of the range. The limit is then what that speed covers
    /// in a quarter of a second, which is returned. None takes it back
    pub fn set_top_speed(&mut self, slot: usize, per_second: impl Into<Option<f32>>) -> Result<f32, MotorGateError> {
        let slot = self.slots.as_mut().get_mut(slot).ok_or(MotorGateError::NoSuchMotor)?;
        let per_second = per_second.into();
        // A NaN is in no range
        if per_second.is_some_and(|speed| !(speed > 0.0 && speed <= MOST_DECLARED_SPEED)) {
            return Err(MotorGateError::TopSpeedRefused {
                highest: MOST_DECLARED_SPEED,
            });
        }
        slot.top_speed = per_second;
        Ok(slot.limit(DEFAULT_MAX_MOVE))
    }

    pub fn add(&mut self, slot: usize, command: Command) {
        if let Some(slot) = self.slots.as_mut().get_mut(slot) {
            slot.command(command);
        }
    }

    /// None if there is nothing to move to: no such slot, a servo without a position, or one that the brain hasn't
    /// commanded. A servo held as stuck gives the position its joint was found at
    pub fn read(&mut self, slot: usize, now: Duration) -> Option<f32> {
        let slot = self.slots.as_mut().get_mut(slot)?;
        if !slot.commanded {
            return None;
        }
        let limit = slot.limit(DEFAULT_MAX_MOVE);
        match slot.position {
            Some(position) => Some(slot.advance(position, limit, now)),
            None => slot.rest,
        }
    }

    fn servo(&mut self, slot: usize) -> Result<&mut Slot, MotorGateError> {
        let slot = self.slots.as_mut().get_mut(slot);
        slot.ok_or(MotorGateError::NoSuchMotor)
    }

    /// Where the joint is, at any time. A held servo goes on from it, a quarter second after it was held at the
    /// earliest. A joint that got no further towards the last value given for 0.3 s, and is more than 0.10 from it, is
    /// stuck: the servo is held, a read gives where the joint is, and it does not jump once it is free. Any reading
    /// further than all before it counts, so a slow joint is only held if it gets no further than before for 0.3 s: one
    /// that takes more than 0.3 s for one step of its sensor, less than that with a jittering sensor, or one that was
    /// knocked back and hasn't passed the place it had got to. How late a
    /// report finds out depends on how often reports come. A brain that goes on commanding the blocked direction
    /// pushes again after the hold, until the joint is found stuck again
    ///
    /// The controller still has to report positions, limit torque and current, and stop the hardware: the gate only
    /// limits the values it gives
    pub fn report_position(&mut self, slot: usize, position: f32, now: Duration) -> Result<(), MotorGateError> {
        if !is_position(position) {
            return Err(MotorGateError::NotAPosition);
        }
        let slot = self.servo(slot)?;
        if slot.position.is_none() {
            if slot.held_since.is_none_or(|at| now.saturating_sub(at) >= HELD_FOR) {
                slot.set_position(position);
            }
        } else if !slot.commanded {
            slot.set_position(position);
        } else if slot.is_stuck(position, now) {
            slot.hold(position, now);
        }
        Ok(())
    }

    /// A start position the controller knows to be right. With the next command the servo goes on from it, also out of a
    /// hold. It is not checked, so the speed limit counts from it: a wrong one makes the servo jump
    pub fn set_start_position(&mut self, slot: usize, position: f32) -> Result<(), MotorGateError> {
        if !is_position(position) {
            return Err(MotorGateError::NotAPosition);
        }
        let slot = self.servo(slot)?;
        slot.set_position(position);
        slot.commanded = false;
        Ok(())
    }

    /// A servo without a position: it must not move
    pub fn is_held(&self, slot: usize) -> bool {
        self.slots.as_ref().get(slot).is_none_or(|slot| slot.position.is_none())
    }

    /// Ends every move towards a target, where it is: for when the brain stops driving, as in a pause
    pub fn end_moves(&mut self) {
        for slot in self.slots.as_mut() {
            (slot.target, slot.commanded) = (None, false);
            // Steps that no read took are dropped
            slot.position = slot.position.and(slot.given);
        }
    }

    /// No command or position is carried across: after a connect or a lost link. Declared top speeds stay, and so does
    /// the time of the last value, so that the limit also holds across a clear
    pub fn clear(&mut self) {
        for slot in self.slots.as_mut() {
            *slot = Slot {
                top_speed: slot.top_speed,
                given_at: slot.given_at,
                ..Slot::new()
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }
    /// The most one read moves at the default limit: 50 ms of 0.10 per 300 ms
    const READ: f32 = 0.1 / 6.0;

    type Gate = MotorGate<[Slot; 1]>;

    fn new_gate() -> Gate {
        MotorGate::new([Slot::new()])
    }

    /// The servo at 0.5, read once
    fn gate() -> Gate {
        let mut gate = new_gate();
        gate.set_start_position(0, 0.5).unwrap();
        gate.add(0, Command::Absolute(0.5));
        gate.read(0, ms(0));
        gate
    }

    fn steps(gate: &mut Gate, slot: usize, count: u32) {
        for _ in 0..count {
            gate.add(slot, Command::Step(0.002));
        }
    }

    fn value(gate: &mut Gate, slot: usize, at: u64) -> Option<f32> {
        gate.read(slot, ms(at))
    }

    fn close(value: Option<f32>, expected: f32) -> bool {
        value.is_some_and(|value| (value - expected).abs() < 1e-5)
    }

    #[test]
    fn steps_below_the_top_speed_all_arrive() {
        let mut gate = gate();
        let mut last = None;
        for at in (10..=200).step_by(10) {
            gate.add(0, Command::Step(0.002));
            last = value(&mut gate, 0, at);
        }
        assert!(close(last, 0.54));
    }

    #[test]
    fn nothing_is_given_before_a_command_which_then_moves_from_the_newest_report() {
        let mut gate: Gate = MotorGate::new([Slot::new()]);
        gate.set_start_position(0, 0.2).unwrap();
        assert_eq!(value(&mut gate, 0, 100), None);
        // Moved by hand before the first command
        gate.report_position(0, 0.5, ms(400)).unwrap();
        gate.report_position(0, 0.7, ms(800)).unwrap();
        assert_eq!(value(&mut gate, 0, 800), None);
        gate.add(0, Command::Step(0.0));
        assert_eq!(value(&mut gate, 0, 850), None, "pushes that cancel out");
        gate.add(0, Command::Absolute(0.0));
        assert!(close(value(&mut gate, 0, 900), 0.7 - READ));
        // A pause, or a clear after a lost link: nothing until the next command
        gate.end_moves();
        assert_eq!(value(&mut gate, 0, 1000), None);
        gate.add(0, Command::Step(0.002));
        assert!(close(value(&mut gate, 0, 1100), 0.702 - READ));
        gate.clear();
        gate.report_position(0, 0.5, ms(1200)).unwrap();
        assert_eq!(value(&mut gate, 0, 1200), None);
    }

    #[test]
    fn a_pause_is_not_saved_up() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(1.0));
        assert!(close(value(&mut gate, 0, 5000), 0.5 + READ));
    }

    #[test]
    fn steps_that_did_not_fit_are_not_caught_up_with() {
        let mut gate = gate();
        // Read in the very instant of the last read, so nothing fits
        gate.add(0, Command::Step(0.05));
        assert!(close(value(&mut gate, 0, 0), 0.5));
        assert!(close(value(&mut gate, 0, 200), 0.5));
    }

    #[test]
    fn many_steps_move_a_servo_at_the_limit_without_a_hold() {
        let mut gate = gate();
        // 0.2 in one read
        steps(&mut gate, 0, 100);
        assert!(close(value(&mut gate, 0, 101), 0.5 + READ));
        // The next step counts from there
        steps(&mut gate, 0, 1);
        assert!(close(value(&mut gate, 0, 201), 0.502 + READ));
    }

    /// The position of a servo at 0.1 on its way to 0.9, read this often
    fn way(every: u64, until: u64) -> f32 {
        let mut gate = gate();
        gate.set_start_position(0, 0.1).unwrap();
        gate.add(0, Command::Absolute(0.9));
        let mut before = 0.1;
        for at in (every..=until).step_by(every as usize) {
            let now = value(&mut gate, 0, at).unwrap();
            assert!(now >= before && now - before <= READ + 1e-5, "{before} to {now}");
            before = now;
        }
        before
    }

    #[test]
    fn a_far_target_is_approached_as_fast_from_20_reads_a_second_up() {
        // A third of the range per second
        for every in [1, 10, 50] {
            assert!((way(every, 1000) - (0.1 + 1.0 / 3.0)).abs() < 1e-3, "every {every} ms");
        }
        // A slower reader gets one read's move each time
        assert!(close(Some(way(100, 1000)), 0.1 + 10.0 * READ));
        assert!(close(Some(way(50, 2500)), 0.9));
    }

    #[test]
    fn a_new_target_halfway_turns_from_where_the_joint_is() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(0.9));
        for at in [50, 100, 150, 200, 250] {
            value(&mut gate, 0, at);
        }
        gate.add(0, Command::Absolute(0.0));
        for at in [300, 350, 400, 450] {
            value(&mut gate, 0, at);
        }
        assert!(close(value(&mut gate, 0, 500), 0.5));
        // A step ends the move
        steps(&mut gate, 0, 1);
        assert!(close(value(&mut gate, 0, 520), 0.502));
        assert!(close(value(&mut gate, 0, 800), 0.502));
    }

    #[test]
    fn no_target_moves_a_servo_without_a_position() {
        let mut gate = new_gate();
        gate.add(0, Command::Absolute(0.9));
        assert!(gate.is_held(0));
        assert_eq!(value(&mut gate, 0, 100), None);
        // The first report is taken, and the earlier target was not kept
        gate.report_position(0, 0.2, ms(200)).unwrap();
        assert_eq!(value(&mut gate, 0, 600), None);
        gate.add(0, Command::Absolute(0.9));
        assert!(close(value(&mut gate, 0, 850), 0.2 + READ));
        gate.clear();
        assert_eq!(value(&mut gate, 0, 1000), None);
    }

    #[test]
    fn a_command_that_is_no_position_moves_nothing() {
        for command in [
            Command::Absolute(f32::NAN),
            Command::Absolute(1.5),
            Command::Absolute(-0.1),
            Command::Step(f32::NAN),
        ] {
            let mut gate = gate();
            gate.add(0, command);
            assert!(close(value(&mut gate, 0, 100), 0.5), "{command:?}");
        }
    }

    #[test]
    fn a_blocked_joint_does_not_jump_once_it_is_free() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(1.0));
        // The joint stays at 0.5 and says so
        let mut at = 0;
        while !gate.is_held(0) {
            let given = value(&mut gate, 0, at).unwrap();
            // A report comes after the read, so one read's move is past the limit before it holds
            assert!(given - 0.5 <= STUCK_BEYOND + 2.0 * READ + 1e-4, "{given}");
            gate.report_position(0, 0.5, ms(at)).unwrap();
            at += 50;
        }
        // While held, the servo is given where the joint is, so it stops pushing
        assert!(close(value(&mut gate, 0, at), 0.5));
        gate.report_position(0, 0.5, ms(at + 300)).unwrap();
        assert!(close(value(&mut gate, 0, at + 301), 0.5));
    }

    #[test]
    fn a_held_servo_gives_nothing_after_its_moves_ended() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(1.0));
        let mut at = 0;
        while !gate.is_held(0) {
            value(&mut gate, 0, at);
            gate.report_position(0, 0.5, ms(at)).unwrap();
            at += 50;
        }
        assert!(close(value(&mut gate, 0, at), 0.5));
        gate.end_moves();
        assert_eq!(value(&mut gate, 0, at + 50), None);
    }

    #[test]
    fn a_held_servo_takes_a_position_only_after_a_quarter_second() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(1.0));
        let mut at = 0;
        while !gate.is_held(0) {
            value(&mut gate, 0, at);
            gate.report_position(0, 0.5, ms(at)).unwrap();
            at += 50;
        }
        // Held at the report before this time
        let held_at = at - 50;
        gate.report_position(0, 0.5, ms(held_at + 249)).unwrap();
        assert!(gate.is_held(0));
        gate.report_position(0, 0.5, ms(held_at + 250)).unwrap();
        assert!(!gate.is_held(0));
    }

    #[test]
    fn an_ended_move_stays_where_it_is() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(1.0));
        let reached = value(&mut gate, 0, 50).unwrap();
        gate.end_moves();
        assert_eq!(value(&mut gate, 0, 100), None);
        gate.add(0, Command::Step(0.002));
        assert!(close(value(&mut gate, 0, 150), reached + 0.002));
    }

    /// Runs a servo from 0.5 to the top. The joint follows the values given at `real` ranges a second from `start`
    /// ms on, and stops at `stop`. Reads every 10 ms, reports every `every` ms. Returns when the servo was held
    fn run_joint(speed: f32, real: f32, start: u64, stop: u64, every: u64, until: u64) -> Option<u64> {
        let mut gate = gate();
        gate.set_top_speed(0, (speed > 0.0).then_some(speed)).unwrap();
        gate.add(0, Command::Absolute(1.0));
        let (mut joint, mut given) = (0.5_f32, 0.5_f32);
        for at in 1..=until {
            if at % 10 == 0 {
                given = value(&mut gate, 0, at).unwrap_or(given);
            }
            if at > start && at <= stop {
                joint += (given - joint).clamp(-real / 1000.0, real / 1000.0);
            }
            if at % every == 0 {
                gate.report_position(0, joint, ms(at)).unwrap();
            }
            if gate.is_held(0) {
                return Some(at);
            }
        }
        None
    }

    #[test]
    fn a_joint_that_follows_at_its_speed_is_never_held() {
        for speed in [None, Some(0.08), Some(2.0), Some(10.0), Some(20.0)] {
            for every in [1, 10, 50, 200, 1000] {
                let mut gate = gate();
                let real = match gate.set_top_speed(0, speed) {
                    Ok(limit) => limit * 4.0,
                    Err(error) => panic!("{error}"),
                };
                let (mut joint, mut given) = (0.5_f32, 0.5_f32);
                for at in 1..=12_000 {
                    // All the way up, then all the way down, and a turn on the way
                    if at % 3000 == 1 {
                        gate.add(0, Command::Absolute(if at % 6000 == 1 { 1.0 } else { 0.0 }));
                    }
                    if at % every == 0 {
                        given = value(&mut gate, 0, at).unwrap_or_else(|| panic!("held at {at} ms, {speed:?} every {every}"));
                    }
                    joint += (given - joint).clamp(-real / 1000.0, real / 1000.0);
                    if at % 5 == 0 {
                        gate.report_position(0, joint.clamp(0.0, 1.0), ms(at)).unwrap();
                    }
                }
            }
        }
    }

    /// Runs a servo from 0.3 upwards. The joint takes `full_range` seconds for its range, or stays where it is, and its
    /// sensor has `steps` steps and a jitter of up to `jitter` of one step. Reports every `every` ms. Returns when the
    /// servo was held
    fn run_sensor(full_range: Option<f32>, steps: f32, jitter: f32, every: u64, seed: u64) -> Option<u64> {
        let mut gate = gate();
        gate.set_start_position(0, 0.3).unwrap();
        gate.add(0, Command::Absolute(1.0));
        let speed = full_range.map_or(0.0, |seconds| 1.0 / seconds);
        let (mut joint, mut given, mut state) = (0.3_f32, 0.3_f32, seed);
        for at in (every..=60_000).step_by(every as usize) {
            given = value(&mut gate, 0, at).unwrap_or(given);
            let most = speed * every as f32 / 1000.0;
            joint += (given - joint).clamp(-most, most);
            let noise = (random(&mut state, 2001) as f32 / 1000.0 - 1.0) * jitter;
            let reading = ((joint * steps + noise).round() / steps).clamp(0.0, 1.0);
            gate.report_position(0, reading, ms(at)).unwrap();
            if gate.is_held(0) {
                return Some(at);
            }
        }
        None
    }

    #[test]
    fn a_slow_joint_that_moves_is_not_held() {
        for every in [10, 50] {
            for seed in 1..=20 {
                for full_range in [30.0, 120.0, 600.0] {
                    assert_eq!(run_sensor(Some(full_range), 65536.0, 0.0, every, seed), None, "{full_range} s");
                    assert_eq!(run_sensor(Some(full_range), 4096.0, 0.0, every, seed), None, "{full_range} s");
                }
                assert_eq!(run_sensor(Some(120.0), 1024.0, 0.0, every, seed), None);
                assert_eq!(run_sensor(Some(30.0), 1024.0, 1.0, every, seed), None);
                assert_eq!(run_sensor(Some(30.0), 250.0, 0.5, every, seed), None);
            }
        }
    }

    /// What the sensor can't tell apart: a joint that takes longer than 0.3 s for one of its steps
    #[test]
    fn a_joint_slower_than_its_sensor_shows_is_held() {
        assert!(run_sensor(Some(600.0), 1024.0, 0.0, 10, 1).is_some());
        assert!(run_sensor(Some(120.0), 250.0, 0.0, 10, 1).is_some());
    }

    #[test]
    fn a_jammed_joint_with_a_jittering_sensor_is_held_within_a_second() {
        for every in [10, 50] {
            for seed in 1..=200 {
                for (steps, jitter) in [(65536.0, 0.0), (4096.0, 1.0), (1024.0, 1.0), (250.0, 0.5)] {
                    let held = run_sensor(None, steps, jitter, every, seed);
                    assert!(held.is_some_and(|held| held <= 1_000), "{steps} {jitter} {every} {seed}: {held:?}");
                }
            }
        }
    }

    #[test]
    fn a_stuck_joint_is_held_after_the_time() {
        for speed in [0.0, 10.0] {
            for stuck_at in [0, 100, 600] {
                let held = run_joint(speed, 0.3, 0, stuck_at, 5, 5_000).expect("held");
                // The time counts from the last new furthest reading, the one as the joint stopped. At the
                // default speed, the value given also has to get 0.10 ahead first
                assert!((stuck_at + 260..=stuck_at + 340).contains(&held), "{speed}, stuck at {stuck_at}: {held}");
            }
        }
    }

    #[test]
    fn a_joint_that_starts_late_is_not_held() {
        for speed in [0.0, 10.0] {
            for every in [5, 50] {
                assert_eq!(run_joint(speed, 4.0, 300 - every, u64::MAX, every, 5_000), None, "{speed} every {every}");
            }
        }
    }

    #[test]
    fn a_joint_blocked_close_to_its_command_is_not_held() {
        let mut gate = gate();
        gate.add(0, Command::Absolute(0.58));
        for at in (10..=3_000).step_by(10) {
            assert!(value(&mut gate, 0, at).is_some());
            gate.report_position(0, 0.5, ms(at)).unwrap();
        }
        assert!(!gate.is_held(0));
    }

    #[test]
    fn a_joint_that_stood_still_has_the_whole_time_again() {
        let mut gate = gate();
        // A load keeps the joint a little short, for long
        for at in (10..=2_000).step_by(10) {
            value(&mut gate, 0, at);
            gate.report_position(0, 0.47, ms(at)).unwrap();
        }
        gate.set_top_speed(0, 10.0).unwrap();
        gate.add(0, Command::Absolute(1.0));
        for at in (2_010..=2_290).step_by(10) {
            value(&mut gate, 0, at);
            gate.report_position(0, 0.47, ms(at)).unwrap();
        }
        assert!(!gate.is_held(0));
    }

    #[test]
    fn rare_reports_hold_a_stuck_joint_at_the_second_one() {
        for every in [400, 1000, 3000] {
            for speed in [0.0, 10.0] {
                assert_eq!(run_joint(speed, 4.0, 0, 0, every, 9_000), Some(2 * every), "{speed} every {every}");
                assert_eq!(run_joint(speed, 4.0, 0, u64::MAX, every, 9_000), None, "{speed} every {every}");
            }
        }
    }

    #[test]
    fn a_declared_speed_does_not_switch_the_limit_off() {
        let mut gate = gate();
        assert!(close(gate.set_top_speed(0, 20.0).ok(), 5.0));
        // Far off and not coming back, at any speed
        for at in [1, 301] {
            gate.report_position(0, 0.3, ms(at)).unwrap();
        }
        assert!(gate.is_held(0));
        for speed in [20.1, f32::INFINITY, f32::NAN, 0.0, -1.0] {
            assert_eq!(
                gate.set_top_speed(0, speed),
                Err(MotorGateError::TopSpeedRefused { highest: 20.0 }),
                "{speed}"
            );
        }
        assert!(close(gate.set_top_speed(0, None).ok(), DEFAULT_MAX_MOVE));
    }

    /// Xorshift, so that a failure comes back
    fn random(state: &mut u64, below: u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state % below
    }

    /// The moves of one motor with their times. No quarter second holds more movement than the limit
    fn moved(moves: &mut std::vec::Vec<(u64, f32)>, at: u64, by: f32, limit: f32) -> bool {
        moves.retain(|(then, _)| at - then <= 250);
        moves.push((at, by));
        moves.iter().map(|(_, by)| by).sum::<f32>() <= limit + 1e-4
    }

    /// Any order of commands, reads, position reports and clears. With `up`, steps go up and targets are the top of
    /// the range, so no value goes down
    fn random_sequences(targets: bool, steps: bool, up: bool) {
        for seed in 1..=20_000u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut gate = new_gate();
            let mut limit = DEFAULT_MAX_MOVE;
            if seed % 5 != 0 {
                limit = gate.set_top_speed(0, [0.08, 2.0, 10.0, 20.0][seed as usize % 5 - 1]).unwrap();
            }
            // The servo's last value, or where its joint was found since
            let mut base: Option<f32> = None;
            let mut moves: std::vec::Vec<(u64, f32)> = Default::default();
            let mut at = 0;
            for turn in 0..300 {
                at += match random(&mut state, 10) {
                    0 => 200 + random(&mut state, 1000),
                    1..=4 => random(&mut state, 100),
                    _ => random(&mut state, 3),
                };
                let number = random(&mut state, 1001) as f32 / 1000.0;
                let near = base.map_or(number, |last| (last + (number - 0.5) / 4.0).clamp(0.0, 1.0));
                let mut reported = if random(&mut state, 2) == 0 { near } else { number };
                if up {
                    reported = base.map_or(number, |last| (last - number / 20.0).max(0.0));
                }
                match random(&mut state, 20) {
                    0..=3 if steps => {
                        let step = (number - 0.5) / 5.0;
                        let step = if up { step.abs() } else { step };
                        for _ in 0..random(&mut state, 8) {
                            gate.add(0, Command::Step(step));
                        }
                    }
                    4..=5 if targets => gate.add(0, Command::Absolute(if up { 1.0 } else { number })),
                    6..=10 => {
                        // Only a position that was taken tells where the joint is
                        let was_held = gate.is_held(0);
                        // Also taken: a report before the first command
                        let waited = !gate.slots[0].commanded;
                        if turn % 2 == 0 {
                            gate.set_start_position(0, reported).unwrap();
                        } else {
                            gate.report_position(0, reported, ms(at)).unwrap();
                        }
                        if !gate.is_held(0) && (turn % 2 == 0 || was_held || waited) {
                            base = Some(reported);
                        }
                    }
                    11 if random(&mut state, 4) == 0 => {
                        gate.clear();
                        base = None;
                    }
                    _ => {
                        let context = std::format!("seed {seed}, turn {turn} at {at} ms");
                        // A held servo is given where its joint was found, which is no move of the gate
                        let held = gate.is_held(0);
                        let Some(given) = gate.read(0, ms(at)) else { continue };
                        if held {
                            continue;
                        }
                        if let Some(base) = base {
                            assert!(moved(&mut moves, at, (given - base).abs(), limit), "{context}: {base} to {given}");
                            assert!(!up || given >= base - 1e-6, "{context}: down from {base} to {given}");
                        }
                        base = Some(given);
                    }
                }
            }
        }
    }

    #[test]
    fn no_quarter_second_holds_more_than_the_limit_towards_targets() {
        random_sequences(true, false, false);
    }

    #[test]
    fn no_quarter_second_holds_more_than_the_limit_with_steps() {
        random_sequences(false, true, false);
    }

    #[test]
    fn no_quarter_second_holds_more_than_the_limit_with_steps_and_targets() {
        random_sequences(true, true, false);
    }

    #[test]
    fn with_commands_only_up_no_value_goes_down() {
        random_sequences(true, true, true);
    }
}
