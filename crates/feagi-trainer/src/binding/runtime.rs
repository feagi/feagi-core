//! Runtime abstraction, generic over frame types so it works with remote or embedded FEAGI.

use crate::binding::reward::RewardSignal;
use crate::error::TrainerError;

/// A FEAGI runtime: submit, step, collect. Reward comes by [`submit_reward`](Self::submit_reward) after output.
/// [`submit_target_motor`](Self::submit_target_motor) is reserved for imitation, before [`step`](Self::step).
pub trait FeagiRuntime {
    /// The encoded sensory payload type this runtime accepts.
    type SensoryFrame;
    /// The motor/OPU output type this runtime produces.
    type MotorFrame;

    /// Submits a frame presented on every burst of the next [`step`](Self::step); steps without a new submit have no input.
    fn submit_sensory(&mut self, frame: Self::SensoryFrame) -> Result<(), TrainerError>;

    /// Stimulates reward channels for the next burst(s), routed to [`RewardTargets`](crate::binding::RewardTargets).
    fn submit_reward(&mut self, signals: &[RewardSignal]) -> Result<(), TrainerError>;

    /// Sends rewards still waiting for a next [`step`](Self::step); call after the last step or they never arrive. Default does nothing.
    fn deliver_waiting_rewards(&mut self) -> Result<(), TrainerError> {
        Ok(())
    }

    /// Reserved imitation channel for a demonstrated action in [`MotorFrame`](Self::MotorFrame) space.
    /// The default returns [`TrainerError::Unsupported`].
    fn submit_target_motor(&mut self, _target: Self::MotorFrame) -> Result<(), TrainerError> {
        Err(TrainerError::Unsupported(
            "target-motor teaching channel not implemented by this runtime".to_string(),
        ))
    }

    /// Advances the runtime by `ticks` bursts.
    fn step(&mut self, ticks: u32) -> Result<(), TrainerError>;

    /// Motor output since the last collection; `Ok(None)` is a silent OPU, not a transport failure.
    fn collect_motor(&mut self) -> Result<Option<Self::MotorFrame>, TrainerError>;
}
