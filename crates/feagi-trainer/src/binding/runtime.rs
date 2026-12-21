//! Runtime abstraction the Trainer drives to execute a sample.
//!
//! `FeagiRuntime` is intentionally generic over its frame types so the Trainer is decoupled
//! from any concrete neuron-data representation. This lets the same orchestration drive:
//!
//! - a **remote** runtime (an existing FEAGI process, over the network), and
//! - an **embedded** runtime (in-process `feagi-npu`, preferred for benchmark determinism),
//!
//! and survive the in-flight NPU/quantization refactor that changes the concrete voxel types.

use crate::binding::reward::RewardSignal;
use crate::error::TrainerError;

/// A FEAGI runtime the Trainer can submit sensory frames to and collect motor frames from.
///
/// `SensoryFrame` is produced by an [`crate::binding::EncoderPlugin`]; `MotorFrame` is
/// consumed by a [`crate::binding::DecoderPlugin`]. Implementations own all FEAGI protocol
/// and tick semantics; the Trainer only sequences submit -> step -> collect.
///
/// ## Supervisory signals
///
/// Two supervisory channels feed learning, injected at different points in the loop:
///
/// - **Reward** ([`submit_reward`](Self::submit_reward)) — affect-channel stimulation. Dataset
///   classification no longer injects Pain/Pleasure (genome-internal). Embodied/control still
///   uses this after a motor frame is observed (pendulum / environment reward).
/// - **Target-motor / teaching** ([`submit_target_motor`](Self::submit_target_motor)) — a
///   *demonstrated* action injected *with sensory input, before* [`step`](Self::step) for
///   supervised forcing (behavior cloning). It is **reserved** here (default `Unsupported`) so
///   the executor loop seam and this contract do not change when imitation lands (plan §5.6).
pub trait FeagiRuntime {
    /// The encoded sensory payload type this runtime accepts.
    type SensoryFrame;
    /// The motor/OPU output type this runtime produces.
    type MotorFrame;

    /// Submits an encoded sensory frame for the next burst(s).
    ///
    /// The frame is presented on every burst of the following [`step`](Self::step), so a
    /// sample is held for `ticks` bursts. Later steps without a new submit carry no sensory
    /// input (silence gaps).
    fn submit_sensory(&mut self, frame: Self::SensoryFrame) -> Result<(), TrainerError>;

    /// Injects affect-channel reward stimulation for the next burst(s). A runtime routes each
    /// channel to its [`RewardTargets`](crate::binding::RewardTargets): the drivers of the run's
    /// listed `synaptic.reward` modulators, or the core Pain/Pleasure/Fear/Hope areas when none
    /// are listed. Called by the executor after the output is observed and scored.
    fn submit_reward(&mut self, signals: &[RewardSignal]) -> Result<(), TrainerError>;

    /// Brings the brain the rewards that still wait for a next [`step`](Self::step). Called once
    /// after the last step of a run, or its last reward would never arrive.
    ///
    /// The default does nothing, for runtimes that give a reward as soon as it is submitted.
    fn deliver_waiting_rewards(&mut self) -> Result<(), TrainerError> {
        Ok(())
    }

    /// Reserved teaching / target-motor channel for imitation (behavior cloning).
    ///
    /// The `target` is a *demonstrated* action expressed in this runtime's own
    /// [`MotorFrame`](Self::MotorFrame) space (the expected motor output). The default returns
    /// [`TrainerError::Unsupported`]; a runtime opts in by overriding this when imitation lands
    /// (plan Phase 5; VLA gap 2). Reserving it keeps the loop seam fixed.
    fn submit_target_motor(&mut self, _target: Self::MotorFrame) -> Result<(), TrainerError> {
        Err(TrainerError::Unsupported(
            "target-motor teaching channel not implemented by this runtime".to_string(),
        ))
    }

    /// Advances the runtime by `ticks` bursts.
    fn step(&mut self, ticks: u32) -> Result<(), TrainerError>;

    /// Collects the motor/OPU output produced since the last collection.
    ///
    /// `Ok(None)` means the brain produced no motor frame in the collect window (silent OPU).
    /// That is not a transport failure. Dataset train does not call this; dataset test treats
    /// `None` as a warning. Embodied control still requires `Some`.
    fn collect_motor(&mut self) -> Result<Option<Self::MotorFrame>, TrainerError>;
}
