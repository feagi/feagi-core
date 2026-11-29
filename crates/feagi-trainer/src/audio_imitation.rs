//! Audio-imitation phase engine.
//!
//! One attempt is four phases, in order: target, gap, attempt, rest. Durations are seconds
//! and become whole bursts through [`seconds_to_whole_bursts`](crate::attempt_loop::seconds_to_whole_bursts).
//! The same held-out speakers are run twice: a trained arm, then an arm whose plastic
//! mappings are frozen with [`LearningFreezeScope::MappingsOnly`] so memory areas keep
//! learning. Reward is off unless the caller turns it on, and then it is one pleasure signal
//! per trained attempt, magnitude equal to the host's attempt score, delivered to
//! `reward_modulator_ids`.

use serde::{Deserialize, Serialize};

use crate::binding::reward::{AffectChannel, RewardSignal};
use crate::error::TrainerError;
use crate::plasticity_freeze::{
    FeagiLearningApi, LearningFreeze, LearningFreezeScope, PlasticityControl,
    PlasticityFreezeOutcome,
};
use crate::reach_hold::seconds_to_whole_bursts;

/// The four phases of one imitation attempt, in schedule order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioPhase {
    /// The target sound is presented.
    Target,
    /// Silence between the target and the attempt.
    Gap,
    /// The brain's attempt.
    Attempt,
    /// Silence before the next attempt.
    Rest,
}

const PHASES: [AudioPhase; 4] = [
    AudioPhase::Target,
    AudioPhase::Gap,
    AudioPhase::Attempt,
    AudioPhase::Rest,
];

/// Which arm an attempt is running on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioArm {
    /// Learning left as the caller had it. This arm is not frozen.
    Trained,
    /// Plastic mappings frozen. Memory areas are not frozen.
    FrozenMappingsOnly,
}

/// Phase durations in seconds. Each one must be a whole number of bursts at the live rate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioPhaseSchedule {
    /// Target phase, seconds.
    pub target_s: f64,
    /// Gap phase, seconds.
    pub gap_s: f64,
    /// Attempt phase, seconds.
    pub attempt_s: f64,
    /// Rest phase, seconds.
    pub rest_s: f64,
}

/// Whole-burst lengths of [`AudioPhaseSchedule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPhaseBursts {
    /// Target phase, bursts.
    pub target: u32,
    /// Gap phase, bursts.
    pub gap: u32,
    /// Attempt phase, bursts.
    pub attempt: u32,
    /// Rest phase, bursts.
    pub rest: u32,
}

impl AudioPhaseSchedule {
    /// Converts every phase with [`seconds_to_whole_bursts`].
    pub fn to_bursts(&self, frequency_hz: f64) -> Result<AudioPhaseBursts, TrainerError> {
        Ok(AudioPhaseBursts {
            target: seconds_to_whole_bursts("target", self.target_s, frequency_hz)?,
            gap: seconds_to_whole_bursts("gap", self.gap_s, frequency_hz)?,
            attempt: seconds_to_whole_bursts("attempt", self.attempt_s, frequency_hz)?,
            rest: seconds_to_whole_bursts("rest", self.rest_s, frequency_hz)?,
        })
    }
}

impl AudioPhaseBursts {
    fn of(self, phase: AudioPhase) -> u32 {
        match phase {
            AudioPhase::Target => self.target,
            AudioPhase::Gap => self.gap,
            AudioPhase::Attempt => self.attempt,
            AudioPhase::Rest => self.rest,
        }
    }
}

/// Optional reward. Off unless `enabled` is set. There is no core-affect fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioImitationReward {
    /// When false, no reward is delivered.
    pub enabled: bool,
    /// `synaptic.reward` modulator ids. Required, and non-empty, when `enabled` is true.
    pub reward_modulator_ids: Vec<String>,
}

impl AudioImitationReward {
    /// Reward left off, with no modulator ids.
    pub fn off() -> Self {
        Self {
            enabled: false,
            reward_modulator_ids: Vec::new(),
        }
    }

    /// Rejects a blank or repeated id, and an enabled reward with no ids.
    pub fn validate(&self) -> Result<(), TrainerError> {
        if !self.enabled {
            return Ok(());
        }
        if self.reward_modulator_ids.is_empty() {
            return Err(TrainerError::Config(
                "reward is enabled and reward_modulator_ids is empty".to_string(),
            ));
        }
        for (index, id) in self.reward_modulator_ids.iter().enumerate() {
            if id.trim().is_empty() {
                return Err(TrainerError::Config(
                    "reward_modulator_ids contains a blank id".to_string(),
                ));
            }
            if self.reward_modulator_ids[..index]
                .iter()
                .any(|earlier| earlier == id)
            {
                return Err(TrainerError::Config(format!(
                    "reward_modulator_ids lists '{id}' more than once"
                )));
            }
        }
        Ok(())
    }
}

/// One phase the engine asked the host to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPhaseStep {
    /// Index into the held-out speaker list.
    pub attempt_index: u32,
    /// Speaker id for this attempt. The same id is used on both arms.
    pub speaker_id: String,
    /// Trained or frozen mappings.
    pub arm: AudioArm,
    /// Which phase this step is.
    pub phase: AudioPhase,
    /// Bursts the host must advance.
    pub bursts: u32,
}

/// What the engine needs from a brain. Tests use a stub; nothing here opens a socket.
pub trait AudioPhaseHost: FeagiLearningApi {
    /// Live burst frequency in hertz.
    fn burst_frequency_hz(&mut self) -> Result<f64, TrainerError>;
    /// Advance one phase. Called once per phase that is not dropped.
    fn run_phase(&mut self, step: &AudioPhaseStep) -> Result<(), TrainerError>;
    /// Score of the attempt phase that just finished, in `[0, 1]`. Called only when reward is on.
    fn attempt_score(&mut self) -> Result<f64, TrainerError>;
    /// Deliver one reward signal to `modulator_ids`.
    fn deliver_reward(
        &mut self,
        modulator_ids: &[String],
        signal: &RewardSignal,
    ) -> Result<(), TrainerError>;
}

/// Result of running both arms on one held-out speaker list.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioImitationReport {
    /// Speakers presented. Each one is one attempt, run on both arms.
    pub attempts: u32,
    /// Phase steps that ran.
    pub phase_runs: u32,
    /// Phase steps that should have run and did not. Zero on a completed run.
    pub dropped_phases: u32,
    /// Freeze outcome of the frozen arm.
    pub frozen_arm: PlasticityFreezeOutcome,
    /// Reward signals delivered. Zero when reward is off, and never on the frozen arm.
    pub reward_deliveries: u32,
    /// Every phase that ran, trained arm first.
    pub steps: Vec<AudioPhaseStep>,
}

/// Runs the trained arm, then the mappings-only frozen arm, on `speakers` in order.
///
/// `control` must not already be frozen. The frozen arm restores its switches before this
/// returns, including when a phase fails.
pub fn run_audio_imitation<H: AudioPhaseHost>(
    control: &mut LearningFreeze<H>,
    schedule: &AudioPhaseSchedule,
    speakers: &[String],
    reward: &AudioImitationReward,
) -> Result<AudioImitationReport, TrainerError> {
    if speakers.is_empty() {
        return Err(TrainerError::Config(
            "audio imitation needs at least one held-out speaker".to_string(),
        ));
    }
    if speakers.iter().any(|speaker| speaker.trim().is_empty()) {
        return Err(TrainerError::Config(
            "held-out speaker id is blank".to_string(),
        ));
    }
    if control.frozen_count() > 0 {
        return Err(TrainerError::Runtime(
            "learning is already frozen".to_string(),
        ));
    }
    reward.validate()?;
    let frequency_hz = control.api_mut().burst_frequency_hz()?;
    let bursts = schedule.to_bursts(frequency_hz)?;
    let mut steps = Vec::new();
    let mut reward_deliveries = 0u32;
    run_arm(
        control,
        AudioArm::Trained,
        &bursts,
        speakers,
        reward,
        &mut steps,
        &mut reward_deliveries,
    )?;
    let previous = control.scope();
    control.set_scope(LearningFreezeScope::MappingsOnly)?;
    let frozen = control.freeze();
    let frozen_arm = match frozen {
        Ok(outcome) => outcome,
        Err(error) => {
            let _ = control.set_scope(previous);
            return Err(error);
        }
    };
    let ran = run_arm(
        control,
        AudioArm::FrozenMappingsOnly,
        &bursts,
        speakers,
        reward,
        &mut steps,
        &mut reward_deliveries,
    );
    let restored = control.restore();
    let scoped = control.set_scope(previous);
    finish(ran, restored, scoped)?;
    let attempts = speakers.len() as u32;
    let dropped_phases = dropped(attempts, &steps);
    Ok(AudioImitationReport {
        attempts,
        phase_runs: steps.len() as u32,
        dropped_phases,
        frozen_arm,
        reward_deliveries,
        steps,
    })
}

fn run_arm<H: AudioPhaseHost>(
    control: &mut LearningFreeze<H>,
    arm: AudioArm,
    bursts: &AudioPhaseBursts,
    speakers: &[String],
    reward: &AudioImitationReward,
    steps: &mut Vec<AudioPhaseStep>,
    reward_deliveries: &mut u32,
) -> Result<(), TrainerError> {
    for (index, speaker) in speakers.iter().enumerate() {
        for phase in PHASES {
            let step = AudioPhaseStep {
                attempt_index: index as u32,
                speaker_id: speaker.clone(),
                arm,
                phase,
                bursts: bursts.of(phase),
            };
            control.api_mut().run_phase(&step)?;
            if phase == AudioPhase::Attempt && reward.enabled && arm == AudioArm::Trained {
                let score = control.api_mut().attempt_score()?;
                if !score.is_finite() || !(0.0..=1.0).contains(&score) {
                    return Err(TrainerError::Evaluation(format!(
                        "attempt score must be finite and in [0, 1], got {score}"
                    )));
                }
                control.api_mut().deliver_reward(
                    &reward.reward_modulator_ids,
                    &RewardSignal {
                        channel: AffectChannel::Pleasure,
                        magnitude: score,
                    },
                )?;
                *reward_deliveries += 1;
            }
            steps.push(step);
        }
    }
    Ok(())
}

fn finish(
    ran: Result<(), TrainerError>,
    restored: Result<(), TrainerError>,
    scoped: Result<(), TrainerError>,
) -> Result<(), TrainerError> {
    let mut notes = Vec::new();
    if let Err(error) = restored {
        notes.push(format!("rollback also failed: {error}"));
    }
    if let Err(error) = scoped {
        notes.push(format!("scope restore failed: {error}"));
    }
    match ran {
        Ok(()) if notes.is_empty() => Ok(()),
        Ok(()) => Err(TrainerError::Runtime(notes.join("; "))),
        Err(error) if notes.is_empty() => Err(error),
        Err(error) => Err(TrainerError::Runtime(format!(
            "{error}; {}",
            notes.join("; ")
        ))),
    }
}

fn dropped(attempts: u32, steps: &[AudioPhaseStep]) -> u32 {
    let mut missing = 0u32;
    for attempt in 0..attempts {
        for arm in [AudioArm::Trained, AudioArm::FrozenMappingsOnly] {
            for phase in PHASES {
                let found = steps.iter().any(|step| {
                    step.attempt_index == attempt && step.arm == arm && step.phase == phase
                });
                if !found {
                    missing += 1;
                }
            }
        }
    }
    missing
}
