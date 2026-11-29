//! Audio-imitation phases on a stub. No live FEAGI.

use feagi_trainer::audio_imitation::{
    run_audio_imitation, AudioArm, AudioImitationReward, AudioPhase, AudioPhaseHost,
    AudioPhaseSchedule, AudioPhaseStep,
};
use feagi_trainer::binding::reward::RewardSignal;
use feagi_trainer::error::TrainerError;
use feagi_trainer::plasticity_freeze::{
    FeagiLearningApi, LearningFreeze, LearningFreezeScope, LearningFreezeState,
};

fn schedule() -> AudioPhaseSchedule {
    AudioPhaseSchedule {
        target_s: 0.1,
        gap_s: 0.1,
        attempt_s: 0.1,
        rest_s: 0.1,
    }
}

fn speakers(count: u32) -> Vec<String> {
    (0..count).map(|index| format!("s{index:03}")).collect()
}

struct Stub {
    state: LearningFreezeState,
    phases: Vec<AudioPhaseStep>,
    rewards: Vec<(Vec<String>, f64)>,
    score_calls: u32,
    saw_memory_frozen: bool,
    saw_mappings_frozen: bool,
    fail: Option<(AudioArm, AudioPhase, u32)>,
}

impl Stub {
    fn new() -> Self {
        Self {
            state: LearningFreezeState::default(),
            phases: Vec::new(),
            rewards: Vec::new(),
            score_calls: 0,
            saw_memory_frozen: false,
            saw_mappings_frozen: false,
            fail: None,
        }
    }
}

impl FeagiLearningApi for Stub {
    fn frozen_state(&mut self) -> Result<LearningFreezeState, TrainerError> {
        Ok(self.state.clone())
    }
    fn plastic_mappings(&mut self) -> Result<Vec<(String, String)>, TrainerError> {
        Ok(vec![("src".to_string(), "dst".to_string())])
    }
    fn memory_areas(&mut self) -> Result<Vec<String>, TrainerError> {
        Ok(vec!["mem_a".to_string(), "mem_b".to_string()])
    }
    fn set_mapping_frozen(
        &mut self,
        src: &str,
        dst: &str,
        frozen: bool,
    ) -> Result<(), TrainerError> {
        let key = (src.to_string(), dst.to_string());
        if frozen {
            self.state.mappings.insert(key);
        } else {
            self.state.mappings.remove(&key);
        }
        Ok(())
    }
    fn set_memory_area_frozen(&mut self, area: &str, frozen: bool) -> Result<(), TrainerError> {
        if frozen {
            self.state.memory_areas.insert(area.to_string());
        } else {
            self.state.memory_areas.remove(area);
        }
        Ok(())
    }
}

impl AudioPhaseHost for Stub {
    fn burst_frequency_hz(&mut self) -> Result<f64, TrainerError> {
        Ok(10.0)
    }
    fn run_phase(&mut self, step: &AudioPhaseStep) -> Result<(), TrainerError> {
        if !self.state.memory_areas.is_empty() {
            self.saw_memory_frozen = true;
        }
        if !self.state.mappings.is_empty() {
            self.saw_mappings_frozen = true;
        }
        if self.fail == Some((step.arm, step.phase, step.attempt_index)) {
            return Err(TrainerError::Runtime("phase refused".to_string()));
        }
        self.phases.push(step.clone());
        Ok(())
    }
    fn attempt_score(&mut self) -> Result<f64, TrainerError> {
        self.score_calls += 1;
        Ok(0.4)
    }
    fn deliver_reward(
        &mut self,
        modulator_ids: &[String],
        signal: &RewardSignal,
    ) -> Result<(), TrainerError> {
        self.rewards
            .push((modulator_ids.to_vec(), signal.magnitude));
        Ok(())
    }
}

#[test]
fn one_hundred_attempts_drop_no_phases_and_mappings_only_leaves_memory_learning() {
    let speakers = speakers(100);
    let mut control = LearningFreeze::new(Stub::new());
    let report = run_audio_imitation(
        &mut control,
        &schedule(),
        &speakers,
        &AudioImitationReward::off(),
    )
    .expect("run");
    assert_eq!(report.attempts, 100);
    assert_eq!(report.phase_runs, 800);
    assert_eq!(report.dropped_phases, 0);
    assert_eq!(report.reward_deliveries, 0);
    assert_eq!(report.frozen_arm.memory_areas_frozen, 0);
    assert!(!report.frozen_arm.memory_formation_paused);
    assert_eq!(report.frozen_arm.mappings_frozen, 1);
    assert!(!control.api().saw_memory_frozen);
    assert!(control.api().saw_mappings_frozen);
    assert!(control.api().state.memory_areas.is_empty());
    assert!(control.api().state.mappings.is_empty());
    assert_eq!(control.frozen_count(), 0);
    assert_eq!(control.api().score_calls, 0);
    let trained: Vec<_> = report
        .steps
        .iter()
        .filter(|step| step.arm == AudioArm::Trained && step.phase == AudioPhase::Target)
        .map(|step| step.speaker_id.clone())
        .collect();
    let frozen: Vec<_> = report
        .steps
        .iter()
        .filter(|step| step.arm == AudioArm::FrozenMappingsOnly && step.phase == AudioPhase::Target)
        .map(|step| step.speaker_id.clone())
        .collect();
    assert_eq!(trained, frozen);
    assert_eq!(trained, speakers);
}

#[test]
fn reward_is_off_by_default_and_when_on_reaches_only_the_trained_arm() {
    let mut quiet = LearningFreeze::new(Stub::new());
    let off = run_audio_imitation(
        &mut quiet,
        &schedule(),
        &speakers(3),
        &AudioImitationReward::off(),
    )
    .expect("off");
    assert_eq!(off.reward_deliveries, 0);
    assert!(quiet.api().rewards.is_empty());

    let reward = AudioImitationReward {
        enabled: true,
        reward_modulator_ids: vec!["mod_a".to_string()],
    };
    let mut control = LearningFreeze::with_scope(Stub::new(), LearningFreezeScope::All);
    let on = run_audio_imitation(&mut control, &schedule(), &speakers(4), &reward).expect("on");
    assert_eq!(on.reward_deliveries, 4);
    assert_eq!(control.api().rewards.len(), 4);
    assert!(control
        .api()
        .rewards
        .iter()
        .all(|(ids, magnitude)| ids == &vec!["mod_a".to_string()] && *magnitude == 0.4));
    assert_eq!(control.api().score_calls, 4);
}

#[test]
fn a_failed_frozen_phase_restores_mappings_and_does_not_freeze_memory() {
    let mut stub = Stub::new();
    stub.fail = Some((AudioArm::FrozenMappingsOnly, AudioPhase::Attempt, 0));
    let mut control = LearningFreeze::new(stub);
    let error = run_audio_imitation(
        &mut control,
        &schedule(),
        &speakers(2),
        &AudioImitationReward::off(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("phase refused"), "{error}");
    assert_eq!(control.frozen_count(), 0);
    assert!(control.api().state.memory_areas.is_empty());
    assert!(control.api().state.mappings.is_empty());
    assert!(!control.api().saw_memory_frozen);
}
