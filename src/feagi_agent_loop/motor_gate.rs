//! Limits motor commands between a burst and a read: a speed limit, and a hold for a joint that is stuck, unless
//! the controller does both ([`SpeedLimit::ByController`]). No
//! clock, logging or heap: the caller passes the time since any fixed start and owns one [`Slot`] per servo and per
//! axis of a pointer
//!
//! **Temporary.** This module, and the agent calls that use it, will be removed and replaced by pipeline stages.
//! Add nothing here that a pipeline stage does

use crate::feagi_agent_loop::agent_loop::SILENCE;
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
/// With [`SpeedLimit::Cautious`], no quarter second holds more movement than [`DEFAULT_MAX_MOVE`]
const LIMIT_WINDOW: Duration = Duration::from_millis(250);
/// The most time one read counts. A longer pause is not saved up, so the first read after it can't jump
const COUNTED: Duration = Duration::from_millis(50);
/// From any position to any other
const WHOLE_RANGE: f32 = 1.0;
/// With [`SpeedLimit::ByController`], how far steps go beyond the last known position, as a fraction of the range
const STEPS_BEYOND: f32 = 0.10;
/// With [`SpeedLimit::ByController`], a joint reported this much further away than its reach is taken as noise
const NOISE: f32 = 0.01;
/// A step cut to exactly a tenth from the joint can land this much further in `f32`
const ROUNDING: f32 = 1e-5;

/// Who limits how fast a joint moves
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SpeedLimit {
    /// The joint's speed is not known: [`DEFAULT_MAX_MOVE`] in a quarter second
    #[default]
    Cautious,
    /// The top speed the joint reaches under load, in ranges per second. A read moves at most that times the time since
    /// the last value, of which 50 ms at most count. Between two reads it is at most the speed times the time plus 50 ms
    TopSpeed(f32),
    /// A read gives the brain's whole target at once, and no joint is held as stuck. The program limits speed and force,
    /// handles a blocked joint (a whole target goes on pushing against an obstacle) and starts moves from the measured
    /// position. When reads give None it makes a controlled stop and keeps holding the load: cutting power drops an arm
    /// or a leg. Steps go at most 0.10 of the range beyond the last reported position, so a program that never reports
    /// positions gets steps only up to 0.10 from the start position: it has to report where its own movement is. The
    /// last position told counts, by a report or as a start position. While steps are followed, a report can change the
    /// next read without a new command: don't take that for one. It keeps the target of steps as near the joint as it was
    /// when the steps began, less the steps back since, and within 0.10 once the two have come that near. A joint up to
    /// 0.01 further away is taken as noise
    ByController,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Absolute(f32),
    Step(f32),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Slot {
    speed_limit: SpeedLimit,
    /// Only with [`SpeedLimit::ByController`]: the last position told, by a report or as a start position
    known: Option<f32>,
    /// How far the target of steps may lie from the joint. None unless the current command came from steps
    reach: Option<f32>,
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
    /// The servo has feedback: once a position was reported, [`MotorGate::end_moves`] keeps only a fresh report
    reports: bool,
    /// The newest report and when it came. None once a newer start position was set
    reported: Option<(f32, Duration)>,
    /// A value of this move was given. Until then a report is where it starts
    started: bool,
}

impl Slot {
    pub fn new() -> Self {
        Self {
            speed_limit: SpeedLimit::Cautious,
            known: None,
            reach: None,
            position: None,
            given: None,
            given_at: None,
            target: None,
            progress: None,
            changed_at: None,
            held_since: None,
            rest: None,
            commanded: false,
            reports: false,
            reported: None,
            started: false,
        }
    }

    /// No command or position stays. The speed limit, the time of the last value and that the servo reports do
    fn clear(&mut self) {
        *self = Slot {
            speed_limit: self.speed_limit,
            given_at: self.given_at,
            reports: self.reports,
            ..Slot::new()
        };
    }

    fn hold(&mut self, position: f32, now: Duration) {
        (self.position, self.target, self.rest) = (None, None, Some(position));
        self.reach = None;
        self.held_since = Some(now);
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Absolute(value) if is_position(value) => {
                // Not kept while held: it would be old by the time a position is known
                if self.position.is_some() {
                    (self.position, self.target) = (self.given, Some(value));
                    self.reach = None;
                    self.commanded = true;
                }
            }
            // A step of 0, as from two pushes that cancel out, is no command
            Command::Step(step) if step.is_finite() && step != 0.0 => {
                if let Some(position) = self.position {
                    // By controller a target no read has taken yet is where the step starts
                    let from = match self.speed_limit {
                        SpeedLimit::ByController => self.target.unwrap_or(position),
                        SpeedLimit::Cautious | SpeedLimit::TopSpeed(_) => position,
                    };
                    let Some(next) = self.stepped(from, step) else { return };
                    let next = next.clamp(0.0, 1.0);
                    if let (SpeedLimit::ByController, Some(known)) = (self.speed_limit, self.known) {
                        self.reach = Some(match self.reach {
                            _ if (next - known).abs() <= STEPS_BEYOND + ROUNDING => STEPS_BEYOND,
                            None => (next - known).abs(),
                            // Only a step back towards the joint shortens it
                            Some(reach) if (from - known) * step < 0.0 => (reach - (next - from).abs()).max(STEPS_BEYOND),
                            Some(reach) => reach,
                        });
                    }
                    // The newest command counts
                    self.target = None;
                    self.position = Some(next);
                    self.commanded = true;
                }
            }
            // No number, a target outside of the range, or a command the motor can't take: nothing moves on it
            _ => {}
        }
    }

    /// Where a step from `position` leads. None if it changes nothing: with [`SpeedLimit::ByController`], a step
    /// further out from a command that is already as far as steps go
    fn stepped(&self, position: f32, step: f32) -> Option<f32> {
        let next = position + step;
        let (SpeedLimit::ByController, Some(known)) = (self.speed_limit, self.known) else {
            return Some(next);
        };
        // Never backwards: a position already further out than steps go stays
        if step > 0.0 {
            let furthest = known + STEPS_BEYOND;
            (position < furthest).then(|| next.min(furthest.max(position)))
        } else {
            let furthest = known - STEPS_BEYOND;
            (position > furthest).then(|| next.max(furthest.min(position)))
        }
    }

    /// How far this read may move, by the time since the last value
    fn allowance(&self, now: Duration) -> f32 {
        let counted = self.given_at.map_or(COUNTED, |at| now.saturating_sub(at).min(COUNTED));
        match self.speed_limit {
            SpeedLimit::Cautious => DEFAULT_MAX_MOVE * (counted.as_secs_f32() / (LIMIT_WINDOW + COUNTED).as_secs_f32()),
            SpeedLimit::TopSpeed(speed) => speed * counted.as_secs_f32(),
            SpeedLimit::ByController => WHOLE_RANGE,
        }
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
    fn advance(&mut self, position: f32, now: Duration) -> f32 {
        let from = self.given.unwrap_or(position);
        let goal = self.target.unwrap_or(position);
        let next = toward(from, goal, self.allowance(now));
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
        self.started = true;
        next
    }

    /// Keeps the target of steps within its reach of a joint reported at `known`
    fn follow(&mut self, known: f32) {
        let (Some(position), Some(reach)) = (self.position, self.reach) else {
            return;
        };
        let mut near = position;
        if (position - known).abs() > reach + NOISE {
            near = position.clamp(known - reach, known + reach);
            (self.position, self.given) = (Some(near), Some(near));
        }
        if (near - known).abs() <= STEPS_BEYOND {
            self.reach = Some(STEPS_BEYOND);
        }
    }

    fn set_position(&mut self, position: f32) {
        (self.position, self.given) = (Some(position), Some(position));
        (self.target, self.progress, self.changed_at, self.held_since, self.rest) = (None, None, None, None, None);
        (self.reach, self.started) = (None, false);
    }

    /// A move that has given no value starts from this report instead. Its target stays, as do the steps not taken
    fn start_from(&mut self, report: f32) {
        let (Some(position), Some(given)) = (self.position, self.given) else {
            return;
        };
        self.position = Some((report + (position - given)).clamp(0.0, 1.0));
        self.given = Some(report);
        (self.progress, self.changed_at) = (None, None);
    }
}

#[non_exhaustive]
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

    /// A new limit ends the move, as [`Self::clear`] does: the servo needs a position and a command again. The same
    /// limit once more changes nothing
    pub fn set_speed_limit(&mut self, slot: usize, limit: SpeedLimit) -> Result<(), MotorGateError> {
        let slot = self.servo(slot)?;
        // A NaN is in no range
        if matches!(limit, SpeedLimit::TopSpeed(speed) if !(speed > 0.0 && speed <= MOST_DECLARED_SPEED)) {
            return Err(MotorGateError::TopSpeedRefused {
                highest: MOST_DECLARED_SPEED,
            });
        }
        if slot.speed_limit != limit {
            slot.clear();
            slot.speed_limit = limit;
        }
        Ok(())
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
        match slot.position {
            Some(position) => Some(slot.advance(position, now)),
            None => slot.rest,
        }
    }

    fn servo(&mut self, slot: usize) -> Result<&mut Slot, MotorGateError> {
        let slot = self.slots.as_mut().get_mut(slot);
        slot.ok_or(MotorGateError::NoSuchMotor)
    }

    /// Where the joint is. A program with feedback goes on reporting it at any time, also while the brain is silent or
    /// paused: after [`Self::end_moves`] the servo takes no command unless its newest report is fresh. A held servo goes on from it, a quarter second after it was held at the
    /// earliest. A joint that got no further towards the last value given for 0.3 s, and is more than 0.10 from it, is
    /// stuck: the servo is held, a read gives where the joint is, and it does not jump once it is free. Any reading
    /// further than all before it counts, so a slow joint is only held if it gets no further than before for 0.3 s: one
    /// that takes more than 0.3 s for one step of its sensor, less than that with a jittering sensor, or one that was
    /// knocked back and hasn't passed the place it had got to. How late a
    /// report finds out depends on how often reports come. A brain that goes on commanding the blocked direction
    /// pushes again after the hold, until the joint is found stuck again. With [`SpeedLimit::ByController`] no joint
    /// is held
    ///
    /// The controller still has to report positions, limit torque and current, and stop the hardware without dropping
    /// its load: the gate only limits the values it gives. With [`SpeedLimit::ByController`] a wrong report makes the
    /// joint jump: leave out failed reads and implausible values, and never let a position wrap from 1 to 0
    pub fn report_position(&mut self, slot: usize, position: f32, now: Duration) -> Result<(), MotorGateError> {
        if !is_position(position) {
            return Err(MotorGateError::NotAPosition);
        }
        let slot = self.servo(slot)?;
        (slot.reports, slot.reported) = (true, Some((position, now)));
        if slot.speed_limit == SpeedLimit::ByController {
            slot.known = Some(position);
            slot.follow(position);
        }
        if slot.position.is_none() {
            if slot.held_since.is_none_or(|at| now.saturating_sub(at) >= HELD_FOR) {
                slot.set_position(position);
            }
        } else if !slot.commanded {
            slot.set_position(position);
        } else if slot.speed_limit != SpeedLimit::ByController && !slot.started {
            slot.start_from(position);
        } else if slot.speed_limit != SpeedLimit::ByController && slot.is_stuck(position, now) {
            slot.hold(position, now);
        }
        Ok(())
    }

    /// A start position the controller knows to be right. With the next command the servo goes on from it, also out of a
    /// hold. It is not checked, and a speed limit counts from it: a wrong one makes the servo jump. A servo that never
    /// reported goes on from its last value after [`Self::end_moves`] with [`SpeedLimit::Cautious`] and
    /// [`SpeedLimit::TopSpeed`] only: it has to keep its power and must not be moved by hand. With
    /// [`SpeedLimit::ByController`] a commanded servo always needs a new report or start position. One that has ever
    /// reported needs a report: see [`Self::report_position`]
    pub fn set_start_position(&mut self, slot: usize, position: f32) -> Result<(), MotorGateError> {
        if !is_position(position) {
            return Err(MotorGateError::NotAPosition);
        }
        let slot = self.servo(slot)?;
        slot.set_position(position);
        (slot.commanded, slot.reported) = (false, None);
        if slot.speed_limit == SpeedLimit::ByController {
            slot.known = Some(position);
        }
        Ok(())
    }

    /// A servo without a position: it must not move
    pub fn is_held(&self, slot: usize) -> bool {
        self.slots.as_ref().get(slot).is_none_or(|slot| slot.position.is_none())
    }

    /// Ends every move towards a target: for when the brain stops driving, as in a pause, or when the program may have
    /// stood still. The joint may then sag or be moved by hand. A servo that reports goes on from its newest report if
    /// that is younger than 0.45 s at `now`, and else needs a report or a start position before it takes a command. With
    /// [`SpeedLimit::ByController`] a commanded servo that never reported needs one too. One that never reported keeps
    /// where it was with [`SpeedLimit::Cautious`] and [`SpeedLimit::TopSpeed`], or it would stay held after every pause:
    /// it has to keep its power and must not be moved by hand
    pub fn end_moves(&mut self, now: Duration) {
        for slot in self.slots.as_mut() {
            // Steps that no read took are dropped
            if slot.reports {
                let is_free = slot.held_since.is_none_or(|at| now.saturating_sub(at) >= HELD_FOR);
                match slot.reported {
                    Some((position, at)) if is_free && now.saturating_sub(at) < SILENCE => slot.set_position(position),
                    _ => slot.position = None,
                }
            } else {
                slot.position = match slot.speed_limit {
                    SpeedLimit::ByController if slot.commanded => None,
                    SpeedLimit::ByController => slot.position,
                    SpeedLimit::Cautious | SpeedLimit::TopSpeed(_) => slot.position.and(slot.given),
                };
            }
            (slot.target, slot.commanded, slot.reach, slot.started) = (None, false, None, false);
        }
    }

    /// No command or position is carried across: after a connect or a lost link. The speed limits stay, and so does
    /// the time of the last value, so that a limit also holds across a clear
    pub fn clear(&mut self) {
        for slot in self.slots.as_mut() {
            slot.clear();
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
        gate_with(SpeedLimit::Cautious)
    }

    fn gate_with(limit: SpeedLimit) -> Gate {
        let mut gate = new_gate();
        gate.set_speed_limit(0, limit).unwrap();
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
        // A pause, or a clear after a lost link: nothing until the next command. The joint followed and says so, and the
        // move goes on from that fresh report
        gate.report_position(0, 0.7 - READ, ms(950)).unwrap();
        gate.end_moves(ms(950));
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
        gate.end_moves(ms(at));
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
        gate.end_moves(ms(50));
        assert_eq!(value(&mut gate, 0, 100), None);
        gate.add(0, Command::Step(0.002));
        assert!(close(value(&mut gate, 0, 150), reached + 0.002));
    }

    #[test]
    fn ended_moves_keep_only_a_fresh_report() {
        for (limit, most) in [(SpeedLimit::Cautious, READ), (SpeedLimit::TopSpeed(0.5), 0.025)] {
            let mut gate = gate_with(limit);
            gate.add(0, Command::Absolute(1.0));
            gate.report_position(0, 0.2, ms(1000)).unwrap();
            // Fresh: the report is the new start, not the value given before
            gate.end_moves(ms(1449));
            assert_eq!(value(&mut gate, 0, 1449), None, "the move ended");
            gate.add(0, Command::Absolute(1.0));
            assert!(close(value(&mut gate, 0, 1449), 0.2 + most));
            // Too old, and again and again
            gate.end_moves(ms(1450));
            gate.end_moves(ms(1500));
            assert!(gate.is_held(0));
            gate.add(0, Command::Absolute(1.0));
            assert_eq!(value(&mut gate, 0, 1500), None);
            // A clear doesn't take away that it reports, and a start position is newer than every report
            gate.report_position(0, 0.7, ms(1600)).unwrap();
            gate.clear();
            gate.set_start_position(0, 0.5).unwrap();
            gate.end_moves(ms(1601));
            assert!(gate.is_held(0));
        }
    }

    #[test]
    fn a_reported_servo_by_controller_waits_too_if_it_was_never_commanded() {
        let mut gate = new_gate();
        gate.set_speed_limit(0, SpeedLimit::ByController).unwrap();
        gate.report_position(0, 0.5, ms(0)).unwrap();
        // Moved to 0.1 without reports
        gate.end_moves(ms(3000));
        gate.add(0, Command::Step(0.002));
        assert_eq!(value(&mut gate, 0, 3000), None);
    }

    /// Reported at 0.5, then a command, and only after it the report that the joint is at 0.1 by now, as after a long
    /// wait for a slow brain. No value of this move is given yet, so it starts from that report
    #[test]
    fn a_report_before_the_first_value_of_a_move_is_its_start() {
        for (limit, most) in [(SpeedLimit::Cautious, READ), (SpeedLimit::TopSpeed(0.5), 0.025)] {
            for (command, expected) in [(Command::Absolute(1.0), 0.1 + most), (Command::Step(0.002), 0.102)] {
                let mut gate = new_gate();
                gate.set_speed_limit(0, limit).unwrap();
                gate.report_position(0, 0.5, ms(0)).unwrap();
                gate.add(0, command);
                gate.report_position(0, 0.1, ms(10_000)).unwrap();
                let first = value(&mut gate, 0, 10_000);
                assert!(close(first, expected), "{limit:?} {command:?}: {first:?}");
                // After the first value a report changes nothing
                gate.report_position(0, 0.3, ms(10_010)).unwrap();
                let second = value(&mut gate, 0, 10_050);
                let on = if matches!(command, Command::Step(_)) { expected } else { expected + most };
                assert!(close(second, on), "{limit:?} {command:?}: {second:?}");
            }
        }
    }

    #[test]
    fn a_servo_without_reports_keeps_its_position_over_ended_moves() {
        let mut gate = gate();
        for _ in 0..3 {
            gate.end_moves(ms(1));
        }
        assert!(!gate.is_held(0));
        gate.add(0, Command::Absolute(1.0));
        assert!(close(value(&mut gate, 0, 50), 0.5 + READ));
    }

    /// Runs a servo from 0.5 to the top. The joint follows the values given at `real` ranges a second from `start`
    /// ms on, and stops at `stop`. Reads every 10 ms, reports every `every` ms. Returns when the servo was held
    fn run_joint(speed: f32, real: f32, start: u64, stop: u64, every: u64, until: u64) -> Option<u64> {
        let mut gate = gate_with(if speed > 0.0 {
            SpeedLimit::TopSpeed(speed)
        } else {
            SpeedLimit::Cautious
        });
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
                let mut gate = gate_with(speed.map_or(SpeedLimit::Cautious, SpeedLimit::TopSpeed));
                let real = speed.unwrap_or(4.0 * DEFAULT_MAX_MOVE);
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
        let mut gate = gate_with(SpeedLimit::TopSpeed(10.0));
        // A load keeps the joint a little short, for long
        for at in (10..=2_000).step_by(10) {
            value(&mut gate, 0, at);
            gate.report_position(0, 0.47, ms(at)).unwrap();
        }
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
        let mut gate = gate_with(SpeedLimit::TopSpeed(20.0));
        // Far off and not coming back, at any speed
        for at in [1, 301] {
            gate.report_position(0, 0.3, ms(at)).unwrap();
        }
        assert!(gate.is_held(0));
        for speed in [20.1, f32::INFINITY, f32::NAN, 0.0, -1.0] {
            assert_eq!(
                gate.set_speed_limit(0, SpeedLimit::TopSpeed(speed)),
                Err(MotorGateError::TopSpeedRefused { highest: 20.0 }),
                "{speed}"
            );
        }
        assert_eq!(gate.set_speed_limit(0, SpeedLimit::Cautious), Ok(()));
    }

    /// Xorshift, so that a failure comes back
    fn random(state: &mut u64, below: u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state % below
    }

    /// The moves of one motor with their times. No quarter second holds more movement than `limit`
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
                let speed = [0.08, 2.0, 10.0, 20.0][seed as usize % 5 - 1];
                gate.set_speed_limit(0, SpeedLimit::TopSpeed(speed)).unwrap();
                // A read also counts up to 50 ms before the quarter second
                limit = speed * (LIMIT_WINDOW + COUNTED).as_secs_f32();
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
                        // And before the first value of a move, which then starts there
                        let waited = !gate.slots[0].started;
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

    /// A gate that leaves the limit to the controller, read at 0.5 and then sent to the top
    fn sent_by_controller() -> Gate {
        let mut gate = gate_with(SpeedLimit::ByController);
        gate.add(0, Command::Absolute(1.0));
        gate
    }

    #[test]
    fn by_controller_gives_the_whole_target_at_once() {
        let mut gate = sent_by_controller();
        assert_eq!(value(&mut gate, 0, 0), Some(1.0));
        gate.add(0, Command::Absolute(0.0));
        assert_eq!(value(&mut gate, 0, 0), Some(0.0));
    }

    #[test]
    fn by_controller_never_holds_a_standing_joint() {
        let mut gate = sent_by_controller();
        for at in (10..=5_000).step_by(10) {
            assert_eq!(value(&mut gate, 0, at), Some(1.0));
            gate.report_position(0, 0.5, ms(at)).unwrap();
            assert!(!gate.is_held(0));
        }
    }

    #[test]
    fn an_ended_move_by_controller_is_not_finished_by_a_step() {
        let mut gate = sent_by_controller();
        value(&mut gate, 0, 50);
        gate.end_moves(ms(50));
        gate.add(0, Command::Step(-0.002));
        assert_eq!(value(&mut gate, 0, 100), None);
        gate.report_position(0, 0.6, ms(150)).unwrap();
        gate.add(0, Command::Step(0.002));
        assert!(close(value(&mut gate, 0, 200), 0.602));
    }

    #[test]
    fn a_position_without_a_command_stays_over_ended_moves() {
        let mut gate = gate_with(SpeedLimit::ByController);
        gate.set_start_position(0, 0.5).unwrap();
        for _ in 0..3 {
            gate.end_moves(ms(1));
        }
        gate.add(0, Command::Absolute(1.0));
        assert_eq!(value(&mut gate, 0, 50), Some(1.0));
    }

    #[test]
    fn a_newer_start_position_moves_the_step_cap() {
        let mut gate = gate_with(SpeedLimit::ByController);
        gate.report_position(0, 0.5, ms(1)).unwrap();
        gate.set_start_position(0, 0.8).unwrap();
        gate.add(0, Command::Step(0.5));
        assert!(close(value(&mut gate, 0, 10), 0.9));
    }

    #[test]
    fn a_loss_halfway_gives_nothing_until_a_report_and_a_command() {
        let mut gate = sent_by_controller();
        value(&mut gate, 0, 50);
        gate.clear();
        gate.add(0, Command::Absolute(1.0));
        assert_eq!(value(&mut gate, 0, 100), None);
        gate.report_position(0, 0.7, ms(150)).unwrap();
        assert_eq!(value(&mut gate, 0, 200), None);
        gate.add(0, Command::Absolute(0.2));
        assert!(close(value(&mut gate, 0, 250), 0.2));
    }

    #[test]
    fn steps_by_controller_stop_a_tenth_beyond_the_last_position() {
        for (step, furthest) in [(0.03, 0.6), (-0.03, 0.4)] {
            let mut gate = gate_with(SpeedLimit::ByController);
            for at in 1..=20 {
                gate.add(0, Command::Step(step));
                value(&mut gate, 0, at);
            }
            assert!(close(value(&mut gate, 0, 21), furthest), "{step}");
        }
    }

    #[test]
    fn a_step_back_by_controller_always_counts() {
        // From the furthest that steps go, and from a whole target that lies further
        for (first, from) in [(Command::Step(0.5), 0.6), (Command::Absolute(1.0), 1.0)] {
            let mut gate = gate_with(SpeedLimit::ByController);
            gate.add(0, first);
            assert!(close(value(&mut gate, 0, 10), from));
            gate.add(0, Command::Step(-0.03));
            assert!(close(value(&mut gate, 0, 20), from - 0.03));
        }
    }

    #[test]
    fn a_step_further_out_leaves_a_whole_target_alone() {
        // Before and after a read took the target
        for read_first in [false, true] {
            let mut gate = sent_by_controller();
            if read_first {
                value(&mut gate, 0, 10);
            }
            gate.add(0, Command::Step(0.002));
            assert_eq!(value(&mut gate, 0, 20), Some(1.0), "{read_first}");
        }
    }

    #[test]
    fn steps_by_controller_go_on_as_the_joint_moves() {
        let mut gate = gate_with(SpeedLimit::ByController);
        let mut joint = 0.5;
        for at in 1..=10 {
            gate.add(0, Command::Step(0.5));
            let given = value(&mut gate, 0, at).unwrap();
            assert!(close(Some(given), joint + STEPS_BEYOND), "{given} from {joint}");
            joint += 0.02;
            gate.report_position(0, joint, ms(at)).unwrap();
        }
    }

    #[test]
    fn changing_the_limit_state_ends_the_move() {
        let states = [
            SpeedLimit::Cautious,
            SpeedLimit::TopSpeed(1.0),
            SpeedLimit::TopSpeed(2.0),
            SpeedLimit::ByController,
        ];
        for from in states {
            for to in states {
                let mut gate = gate_with(from);
                gate.add(0, Command::Absolute(1.0));
                gate.set_speed_limit(0, to).unwrap();
                assert_eq!(value(&mut gate, 0, 50).is_none(), from != to, "{from:?} to {to:?}");
                assert_eq!(gate.is_held(0), from != to, "{from:?} to {to:?}");
            }
        }
    }

    #[test]
    fn a_stated_speed_is_reached_exactly_from_20_reads_a_second_up() {
        for every in [1, 10, 50] {
            let mut gate = gate_with(SpeedLimit::TopSpeed(0.3));
            gate.add(0, Command::Absolute(1.0));
            let mut last = None;
            for at in (every..=1_000).step_by(every as usize) {
                last = value(&mut gate, 0, at);
            }
            assert!(close(last, 0.8), "every {every} ms: {last:?}");
        }
    }

    #[test]
    fn no_interval_holds_more_than_the_stated_speed() {
        for seed in 1..=2_000u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let speed = [0.08, 0.5, 2.0, 20.0][seed as usize % 4];
            let mut gate = gate_with(SpeedLimit::TopSpeed(speed));
            let mut reads = std::vec![(0, 0.5_f32)];
            let mut at = 0;
            for _ in 0..60 {
                at += random(&mut state, 120);
                gate.add(0, Command::Absolute(random(&mut state, 2) as f32));
                let given = value(&mut gate, 0, at).unwrap();
                reads.push((at, given));
                let mut moved = 0.0;
                for pair in reads.windows(2).rev() {
                    moved += (pair[1].1 - pair[0].1).abs();
                    let most = speed * (ms(at - pair[0].0) + COUNTED).as_secs_f32();
                    assert!(moved <= most + 1e-4, "seed {seed} at {at} ms: {moved} of {most}");
                }
            }
        }
    }

    #[test]
    fn a_joint_that_follows_at_exactly_its_speed_is_never_held() {
        for speed in [0.08, 0.5, 2.0, 20.0] {
            for every in [1, 10, 50] {
                let mut gate = gate_with(SpeedLimit::TopSpeed(speed));
                let (mut joint, mut given) = (0.5_f32, 0.5_f32);
                for at in 1..=12_000 {
                    if at % 3000 == 1 {
                        gate.add(0, Command::Absolute(if at % 6000 == 1 { 1.0 } else { 0.0 }));
                    }
                    if at % every == 0 {
                        given = value(&mut gate, 0, at).unwrap();
                    }
                    joint += (given - joint).clamp(-speed / 1000.0, speed / 1000.0);
                    if at % 5 == 0 {
                        gate.report_position(0, joint.clamp(0.0, 1.0), ms(at)).unwrap();
                        assert!(!gate.is_held(0), "speed {speed}, every {every} ms, at {at} ms");
                    }
                }
            }
        }
    }

    #[test]
    fn a_clear_keeps_all_three_states() {
        for limit in [SpeedLimit::Cautious, SpeedLimit::TopSpeed(2.0), SpeedLimit::ByController] {
            let mut gate = gate_with(limit);
            gate.clear();
            assert_eq!(gate.slots[0].speed_limit, limit);
        }
    }

    /// A gate by controller with a joint at 0.5, stepped as far as steps go
    fn stepped_from_the_middle(step: f32) -> Gate {
        let mut gate = gate_with(SpeedLimit::ByController);
        gate.add(0, Command::Step(step));
        value(&mut gate, 0, 10);
        gate
    }

    #[test]
    fn steps_follow_a_joint_that_is_pushed_back() {
        let mut gate = stepped_from_the_middle(0.5);
        gate.report_position(0, 0.2, ms(20)).unwrap();
        assert!(close(value(&mut gate, 0, 30), 0.3));
        gate.add(0, Command::Step(-0.03));
        assert!(close(value(&mut gate, 0, 40), 0.27));
    }

    #[test]
    fn steps_follow_a_joint_that_is_pushed_up() {
        let mut gate = stepped_from_the_middle(-0.5);
        gate.report_position(0, 0.8, ms(20)).unwrap();
        assert!(close(value(&mut gate, 0, 30), 0.7));
        gate.add(0, Command::Step(0.03));
        assert!(close(value(&mut gate, 0, 40), 0.73));
    }

    #[test]
    fn a_pushed_joint_that_travels_back_gets_nothing_further() {
        let mut gate = stepped_from_the_middle(0.5);
        for (at, joint) in [(20, 0.2), (30, 0.25), (40, 0.3)] {
            gate.report_position(0, joint, ms(at)).unwrap();
            assert!(close(value(&mut gate, 0, at + 1), 0.3), "{joint}");
        }
    }

    #[test]
    fn steps_follow_several_pushes_in_a_row() {
        let mut gate = stepped_from_the_middle(0.5);
        for (at, joint) in [(20, 0.3), (30, 0.2), (40, 0.05)] {
            gate.report_position(0, joint, ms(at)).unwrap();
            assert!(close(value(&mut gate, 0, at + 1), joint + STEPS_BEYOND), "{joint}");
        }
    }

    #[test]
    fn reports_leave_a_whole_target_alone() {
        let mut gate = sent_by_controller();
        for (at, joint) in [(10, 0.2), (30, 0.0)] {
            gate.report_position(0, joint, ms(at)).unwrap();
            assert_eq!(value(&mut gate, 0, at + 1), Some(1.0));
        }
    }

    #[test]
    fn a_small_step_after_a_whole_target_stays_while_the_joint_approaches() {
        let mut gate = sent_by_controller();
        value(&mut gate, 0, 10);
        gate.add(0, Command::Step(-0.03));
        for (at, joint) in [(20, 0.55), (30, 0.7), (40, 0.95)] {
            gate.report_position(0, joint, ms(at)).unwrap();
            assert!(close(value(&mut gate, 0, at + 1), 0.97), "{joint}");
        }
    }

    /// The joint's sensor shows 0.005 less every other time
    fn noisy(turn: u64) -> f32 {
        if turn % 2 == 0 {
            0.495
        } else {
            0.5
        }
    }

    /// Sent to the top, then stepped back to 0.97 with the joint still at 0.5
    fn stepped_after_a_whole_target() -> Gate {
        let mut gate = sent_by_controller();
        value(&mut gate, 0, 0);
        gate.add(0, Command::Step(-0.03));
        gate
    }

    #[test]
    fn noise_does_not_shorten_a_move() {
        let mut gate = stepped_after_a_whole_target();
        for turn in 0..100 {
            gate.report_position(0, noisy(turn), ms(turn * 10)).unwrap();
        }
        let given = value(&mut gate, 0, 1000).unwrap();
        assert!(given >= 0.965 - 1e-5, "{given}");
    }

    #[test]
    fn a_noisy_joint_arrives_and_is_then_followed_closely() {
        let mut gate = stepped_after_a_whole_target();
        let (mut joint, mut given, mut state) = (0.5_f32, 0.97_f32, 7_u64);
        for at in (10..=4_000).step_by(10) {
            given = value(&mut gate, 0, at).unwrap();
            joint += (given - joint).clamp(-0.0025, 0.0025);
            let noise = (random(&mut state, 1001) as f32 - 500.0) / 100_000.0;
            gate.report_position(0, (joint + noise).clamp(0.0, 1.0), ms(at)).unwrap();
        }
        assert!(given >= 0.965 - 1e-5, "{given}");
        gate.add(0, Command::Step(-0.002));
        gate.add(0, Command::Step(-0.002));
        gate.report_position(0, 0.5, ms(4_010)).unwrap();
        let pushed = value(&mut gate, 0, 4_020).unwrap();
        assert!(pushed <= 0.60 + 1e-5, "{pushed}");
    }

    #[test]
    fn noise_takes_at_most_itself_from_steps() {
        let mut gate = stepped_from_the_middle(0.5);
        for turn in 0..100 {
            gate.report_position(0, noisy(turn), ms(20 + turn * 10)).unwrap();
        }
        let given = value(&mut gate, 0, 2_000).unwrap();
        assert!((0.595 - 1e-5..=0.6 + 1e-5).contains(&given), "{given}");
    }

    #[test]
    fn steps_back_and_noise_take_the_steps_and_at_most_the_noise() {
        let mut gate = stepped_after_a_whole_target();
        for turn in 0..100 {
            gate.add(0, Command::Step(-0.001));
            gate.report_position(0, noisy(turn), ms(10 + turn * 10)).unwrap();
            let given = value(&mut gate, 0, 10 + turn * 10).unwrap();
            let stepped = 0.97 - 0.001 * (turn + 1) as f32;
            assert!((stepped - 0.005 - 1e-4..=stepped + 1e-4).contains(&given), "turn {turn}: {given}");
        }
    }

    #[test]
    fn a_step_starts_from_a_target_that_no_read_has_taken() {
        // The target read first, the unread one, the step and the result
        for (first, unread, step, expected) in [(1.0, 0.2, 0.03, 0.23), (0.0, 0.8, -0.03, 0.77)] {
            let mut gate = gate_with(SpeedLimit::ByController);
            gate.add(0, Command::Absolute(first));
            value(&mut gate, 0, 10);
            gate.add(0, Command::Absolute(unread));
            gate.add(0, Command::Step(step));
            let given = value(&mut gate, 0, 20);
            assert!(close(given, expected), "{given:?}");
        }
        for (unread, step, expected) in [(1.0, -0.03, 0.97), (0.0, 0.03, 0.03)] {
            let mut gate = gate_with(SpeedLimit::ByController);
            gate.add(0, Command::Absolute(unread));
            gate.add(0, Command::Step(step));
            let given = value(&mut gate, 0, 10);
            assert!(close(given, expected), "{given:?}");
        }
    }

    #[test]
    fn a_step_that_comes_near_the_joint_is_then_followed_closely() {
        let mut gate = stepped_after_a_whole_target();
        value(&mut gate, 0, 10);
        gate.report_position(0, 0.8, ms(20)).unwrap();
        gate.add(0, Command::Step(-0.1));
        assert!(close(value(&mut gate, 0, 30), 0.87));
        gate.report_position(0, 0.6, ms(40)).unwrap();
        let given = value(&mut gate, 0, 50);
        assert!(close(given, 0.7), "{given:?}");
    }

    #[test]
    fn noise_takes_nothing_where_the_reach_drops() {
        for joint in [0.868, 0.87, 0.873] {
            let mut gate = stepped_after_a_whole_target();
            let mut state = 11_u64;
            for at in 1..=300 {
                let noise = (random(&mut state, 1001) as f32 - 500.0) / 100_000.0;
                gate.report_position(0, joint + noise, ms(at * 10)).unwrap();
            }
            let given = value(&mut gate, 0, 4_000);
            assert!(close(given, 0.97), "{joint}: {given:?}");
        }
        // A step that ends a little more than a tenth from the joint keeps its longer reach, both ways
        for (end, back, joint, expected) in [(1.0, -1.0, 0.8, 0.9095), (0.0, 1.0, 0.2, 0.0905)] {
            let mut gate = gate_with(SpeedLimit::ByController);
            gate.add(0, Command::Absolute(end));
            value(&mut gate, 0, 10);
            gate.add(0, Command::Step(0.03 * back));
            value(&mut gate, 0, 20);
            gate.report_position(0, joint, ms(30)).unwrap();
            gate.add(0, Command::Step(0.0605 * back));
            assert!(close(value(&mut gate, 0, 40), expected));
            gate.report_position(0, joint - 0.005, ms(50)).unwrap();
            gate.report_position(0, joint + 0.005, ms(60)).unwrap();
            let given = value(&mut gate, 0, 70);
            assert!(close(given, expected), "{joint}: {given:?}");
        }
    }

    /// Sent to one end, stepped a little back, then far back past a joint at `joint`, where the step is cut a tenth beyond it.
    /// Returns what a read gives after the joint is reported at that end again
    fn cut_a_tenth_beyond(up: bool, joint: f32, step: f32) -> Option<f32> {
        let (start, end, back) = if up { (0.3, 1.0, -1.0) } else { (0.7, 0.0, 1.0) };
        let mut gate = new_gate();
        gate.set_speed_limit(0, SpeedLimit::ByController).unwrap();
        gate.set_start_position(0, start).unwrap();
        gate.add(0, Command::Absolute(end));
        value(&mut gate, 0, 0);
        gate.add(0, Command::Step(0.01 * back));
        value(&mut gate, 0, 10);
        gate.report_position(0, joint, ms(20)).unwrap();
        gate.add(0, Command::Step(step * back));
        value(&mut gate, 0, 30);
        gate.report_position(0, end, ms(40)).unwrap();
        value(&mut gate, 0, 50)
    }

    #[test]
    fn a_step_cut_a_tenth_beyond_the_joint_is_then_followed_closely() {
        for (up, joint, expected) in [(true, 0.746, 0.9), (false, 0.254, 0.1)] {
            let given = cut_a_tenth_beyond(up, joint, 0.8);
            assert!(close(given, expected), "{joint}: {given:?}");
        }
        for turn in 0..1_000 {
            let joint = 0.1 + 0.00078 * turn as f32;
            for (up, joint, expected) in [(true, joint, 0.9), (false, 1.0 - joint, 0.1)] {
                let given = cut_a_tenth_beyond(up, joint, 1.0);
                assert!(close(given, expected), "{joint}: {given:?}");
            }
        }
    }

    /// By controller with nothing left to read: every step starts from the newest target
    struct Plain {
        known: f32,
        target: f32,
        reach: Option<f32>,
    }

    impl Plain {
        fn step(&mut self, step: f32) {
            let (from, out) = (self.target, self.known + STEPS_BEYOND.copysign(step));
            let next = if step > 0.0 {
                if from >= out {
                    return;
                }
                (from + step).min(out)
            } else {
                if from <= out {
                    return;
                }
                (from + step).max(out)
            };
            self.target = next.clamp(0.0, 1.0);
            let apart = (self.target - self.known).abs();
            self.reach = Some(match self.reach {
                _ if apart <= STEPS_BEYOND + ROUNDING => STEPS_BEYOND,
                None => apart,
                Some(reach) if (from - self.known) * step < 0.0 => (reach - (self.target - from).abs()).max(STEPS_BEYOND),
                Some(reach) => reach,
            });
        }

        fn report(&mut self, known: f32) {
            self.known = known;
            let Some(reach) = self.reach else { return };
            if (self.target - known).abs() > reach + NOISE {
                self.target = self.target.clamp(known - reach, known + reach);
            }
            if (self.target - known).abs() <= STEPS_BEYOND {
                self.reach = Some(STEPS_BEYOND);
            }
        }
    }

    #[test]
    fn a_step_on_an_unread_target_is_as_on_a_read_one() {
        for seed in 1..=2_000_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut gate = gate_with(SpeedLimit::ByController);
            let mut plain = Plain {
                known: 0.5,
                target: 0.5,
                reach: None,
            };
            for turn in 1..=100 {
                let number = random(&mut state, 1001) as f32 / 1000.0;
                match random(&mut state, 4) {
                    0 => {
                        gate.add(0, Command::Absolute(number));
                        (plain.target, plain.reach) = (number, None);
                    }
                    1 if number != 0.5 => {
                        gate.add(0, Command::Step((number - 0.5) / 5.0));
                        plain.step((number - 0.5) / 5.0);
                    }
                    2 => {
                        gate.report_position(0, number, ms(turn)).unwrap();
                        plain.report(number);
                    }
                    _ => {
                        let given = value(&mut gate, 0, turn);
                        assert!(close(given, plain.target), "seed {seed}, turn {turn}: {given:?}, not {}", plain.target);
                    }
                }
            }
        }
    }
}
