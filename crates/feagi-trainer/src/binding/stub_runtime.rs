//! Deterministic test [`FeagiRuntime`], not a FEAGI simulation: motor output is a pure function of the last input, submits are recorded.

use crate::binding::reward::RewardSignal;
use crate::binding::runtime::FeagiRuntime;
use crate::error::TrainerError;

/// In-process test runtime with `Vec<f64>` frames; motor output is [`StubFeagiRuntime::transform`] of the last input.
#[derive(Debug, Clone)]
pub struct StubFeagiRuntime {
    transform: fn(&[f64]) -> Vec<f64>,
    last_sensory: Option<Vec<f64>>,
    burst_count: u64,
    motor_collects: u64,
    submitted_rewards: Vec<RewardSignal>,
    rewards_delivered: usize,
    submitted_targets: Vec<Vec<f64>>,
    teaching_supported: bool,
    emit_motor: bool,
}

impl StubFeagiRuntime {
    /// Motor output is `transform(last_sensory)`; without `teaching_supported`, `submit_target_motor` returns [`TrainerError::Unsupported`].
    pub fn new(transform: fn(&[f64]) -> Vec<f64>, teaching_supported: bool) -> Self {
        Self {
            transform,
            last_sensory: None,
            burst_count: 0,
            motor_collects: 0,
            submitted_rewards: Vec::new(),
            rewards_delivered: 0,
            submitted_targets: Vec::new(),
            teaching_supported,
            emit_motor: true,
        }
    }

    /// Identity stub that never emits a motor frame (silent OPU).
    pub fn silent() -> Self {
        let mut runtime = Self::identity();
        runtime.emit_motor = false;
        runtime
    }

    /// Creates an identity stub (motor output echoes the last sensory frame), no teaching.
    pub fn identity() -> Self {
        Self::new(|sensory| sensory.to_vec(), false)
    }

    /// Total bursts advanced via [`FeagiRuntime::step`] since construction.
    pub fn burst_count(&self) -> u64 {
        self.burst_count
    }

    /// Reward signals submitted so far, in submission order.
    pub fn submitted_rewards(&self) -> &[RewardSignal] {
        &self.submitted_rewards
    }

    /// How many of the submitted signals a later step, or the end of the run, brought to the brain.
    pub fn rewards_delivered(&self) -> usize {
        self.rewards_delivered
    }

    /// Target-motor (teaching) frames submitted so far, in submission order.
    pub fn submitted_targets(&self) -> &[Vec<f64>] {
        &self.submitted_targets
    }

    /// How many times [`FeagiRuntime::collect_motor`] was called.
    pub fn motor_collects(&self) -> u64 {
        self.motor_collects
    }
}

impl FeagiRuntime for StubFeagiRuntime {
    type SensoryFrame = Vec<f64>;
    type MotorFrame = Vec<f64>;

    fn submit_sensory(&mut self, frame: Self::SensoryFrame) -> Result<(), TrainerError> {
        self.last_sensory = Some(frame);
        Ok(())
    }

    fn submit_reward(&mut self, signals: &[RewardSignal]) -> Result<(), TrainerError> {
        self.submitted_rewards.extend_from_slice(signals);
        Ok(())
    }

    fn submit_target_motor(&mut self, target: Self::MotorFrame) -> Result<(), TrainerError> {
        if !self.teaching_supported {
            return Err(TrainerError::Unsupported("stub runtime constructed without teaching support".to_string()));
        }
        self.submitted_targets.push(target);
        Ok(())
    }

    fn step(&mut self, ticks: u32) -> Result<(), TrainerError> {
        self.burst_count += u64::from(ticks);
        self.deliver_waiting_rewards()
    }

    fn deliver_waiting_rewards(&mut self) -> Result<(), TrainerError> {
        self.rewards_delivered = self.submitted_rewards.len();
        Ok(())
    }

    fn collect_motor(&mut self) -> Result<Option<Self::MotorFrame>, TrainerError> {
        self.motor_collects += 1;
        if !self.emit_motor {
            return Ok(None);
        }
        match &self.last_sensory {
            Some(sensory) => Ok(Some((self.transform)(sensory))),
            None => Err(TrainerError::Runtime(
                "collect_motor called before any sensory frame was submitted".to_string(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::reward::AffectChannel;

    /// A runtime that implements only the required methods so the reserved
    /// `submit_target_motor` default (Unsupported) is exercised directly.
    struct MinimalRuntime;

    impl FeagiRuntime for MinimalRuntime {
        type SensoryFrame = ();
        type MotorFrame = ();

        fn submit_sensory(&mut self, _frame: ()) -> Result<(), TrainerError> {
            Ok(())
        }
        fn submit_reward(&mut self, _signals: &[RewardSignal]) -> Result<(), TrainerError> {
            Ok(())
        }
        fn step(&mut self, _ticks: u32) -> Result<(), TrainerError> {
            Ok(())
        }
        fn collect_motor(&mut self) -> Result<Option<()>, TrainerError> {
            Ok(Some(()))
        }
    }

    fn pleasure(magnitude: f64) -> RewardSignal {
        RewardSignal {
            channel: AffectChannel::Pleasure,
            magnitude,
        }
    }

    #[test]
    fn loop_sequences_submit_step_collect() {
        let mut runtime = StubFeagiRuntime::identity();
        runtime.submit_sensory(vec![0.1, 0.2, 0.7]).unwrap();
        runtime.step(4).unwrap();
        let motor = runtime.collect_motor().unwrap();
        assert_eq!(motor, Some(vec![0.1, 0.2, 0.7]));
        assert_eq!(runtime.burst_count(), 4);
    }

    #[test]
    fn transform_is_applied_to_latest_sensory() {
        let mut runtime = StubFeagiRuntime::new(|s| s.iter().map(|v| v * 2.0).collect(), false);
        runtime.submit_sensory(vec![1.0, 2.0]).unwrap();
        runtime.submit_sensory(vec![3.0, 4.0]).unwrap();
        assert_eq!(runtime.collect_motor().unwrap(), Some(vec![6.0, 8.0]));
    }

    #[test]
    fn silent_runtime_returns_no_motor_frame() {
        let mut runtime = StubFeagiRuntime::silent();
        runtime.submit_sensory(vec![1.0]).unwrap();
        runtime.step(1).unwrap();
        assert_eq!(runtime.collect_motor().unwrap(), None);
        assert_eq!(runtime.motor_collects(), 1);
    }

    #[test]
    fn collect_before_submit_errors() {
        let mut runtime = StubFeagiRuntime::identity();
        assert!(matches!(runtime.collect_motor(), Err(TrainerError::Runtime(_))));
    }

    #[test]
    fn reward_signals_are_recorded_in_order() {
        let mut runtime = StubFeagiRuntime::identity();
        runtime.submit_reward(&[pleasure(0.8)]).unwrap();
        runtime.submit_reward(&[pleasure(0.5)]).unwrap();
        let recorded = runtime.submitted_rewards();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].magnitude, 0.8);
        assert_eq!(recorded[1].magnitude, 0.5);
    }

    #[test]
    fn target_motor_default_is_unsupported() {
        let mut runtime = MinimalRuntime;
        assert!(matches!(runtime.submit_target_motor(()), Err(TrainerError::Unsupported(_))));
    }

    #[test]
    fn target_motor_unsupported_when_not_enabled() {
        let mut runtime = StubFeagiRuntime::identity();
        assert!(matches!(runtime.submit_target_motor(vec![0.0]), Err(TrainerError::Unsupported(_))));
        assert!(runtime.submitted_targets().is_empty());
    }

    #[test]
    fn target_motor_recorded_when_teaching_enabled() {
        let mut runtime = StubFeagiRuntime::new(|s| s.to_vec(), true);
        runtime.submit_target_motor(vec![0.3, 0.7]).unwrap();
        assert_eq!(runtime.submitted_targets(), &[vec![0.3, 0.7]]);
    }
}
