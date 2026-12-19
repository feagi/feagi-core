//! Audio-imitation session against a stub body.

use std::collections::BTreeSet;

use feagi_trainer::audio_imitation::{AudioArm, AudioImitationReward, AudioPhaseSchedule};
use feagi_trainer::audio_imitation_session::{
    raised_foreign_sources, run_audio_imitation_session, voiced_fraction, write_pcm16_wav,
    AudioImitationBody, AudioImitationSession, AudioOutputClip, AudioTimeMark, ImitationToken,
    SensorySourceCount,
};
use feagi_trainer::binding::reward::RewardSignal;
use feagi_trainer::error::TrainerError;
use feagi_trainer::metrics::SpectralSequenceScoreConfig;
use feagi_trainer::plasticity_freeze::{FeagiLearningApi, LearningFreeze, LearningFreezeState};
use feagi_trainer::run_data::{RecordingRunDataSink, RunDataValue};

struct Stub {
    state: LearningFreezeState,
    burst: u64,
    queued: Vec<f32>,
    sources: Option<Vec<SensorySourceCount>>,
    rewards: u32,
    wavs: Vec<String>,
    reads: u32,
    inject_second_source: bool,
}

impl Stub {
    fn new(sources: Option<Vec<SensorySourceCount>>) -> Self {
        Self {
            state: LearningFreezeState::default(),
            burst: 10,
            queued: Vec::new(),
            sources,
            rewards: 0,
            wavs: Vec::new(),
            reads: 0,
            inject_second_source: false,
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
        Ok(vec!["memory".to_string()])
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

impl AudioImitationBody for Stub {
    fn burst_frequency_hz(&mut self) -> Result<f64, TrainerError> {
        Ok(10.0)
    }
    fn burst_count(&mut self) -> Result<u64, TrainerError> {
        Ok(self.burst)
    }
    fn wait_until_burst(&mut self, burst: u64) -> Result<(), TrainerError> {
        if burst < self.burst {
            return Err(TrainerError::Runtime("burst target is behind".into()));
        }
        self.burst = burst;
        Ok(())
    }
    fn queue_world_sound(&mut self, pcm: &[f32], sample_rate_hz: u32) -> Result<(), TrainerError> {
        if sample_rate_hz == 0 {
            return Err(TrainerError::Config("sample rate is 0".into()));
        }
        self.queued = pcm.to_vec();
        Ok(())
    }
    fn clear_world_sound(&mut self) -> Result<(), TrainerError> {
        self.queued.clear();
        Ok(())
    }
    fn mark_output(&mut self) -> Result<AudioTimeMark, TrainerError> {
        Ok(AudioTimeMark {
            burst: self.burst,
            output_sample: 0,
        })
    }
    fn output_clip_since(&mut self, mark: &AudioTimeMark) -> Result<AudioOutputClip, TrainerError> {
        let _ = mark;
        Ok(AudioOutputClip {
            samples: tone(1024),
            sample_rate_hz: 16_000,
            brain_active: true,
            start_s: 0.0,
            end_s: 1024.0 / 16_000.0,
        })
    }
    fn write_attempt_wav(
        &mut self,
        file_name: &str,
        pcm: &[f32],
        sample_rate_hz: u32,
    ) -> Result<String, TrainerError> {
        let path = std::env::temp_dir().join(file_name);
        write_pcm16_wav(&path, pcm, sample_rate_hz)?;
        self.wavs.push(path.display().to_string());
        Ok(path.display().to_string())
    }
    fn sensory_sources(&mut self) -> Result<Option<Vec<SensorySourceCount>>, TrainerError> {
        self.reads += 1;
        let mut sources = self.sources.clone();
        if self.inject_second_source && self.reads > 1 {
            if let Some(rows) = sources.as_mut() {
                rows.push(SensorySourceCount {
                    source_id: "mic".into(),
                    frames_received: 1,
                    sequential_frames_received: 0,
                });
            }
        }
        Ok(sources)
    }
    fn deliver_reward(
        &mut self,
        ids: &[String],
        signal: &RewardSignal,
    ) -> Result<(), TrainerError> {
        if ids.is_empty() || !signal.magnitude.is_finite() {
            return Err(TrainerError::Config("reward was not deliverable".into()));
        }
        self.rewards += 1;
        Ok(())
    }
}

fn tone(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (2.0 * std::f32::consts::PI * 400.0 * i as f32 / 16_000.0).sin() * 0.4)
        .collect()
}

fn session(reward: bool) -> AudioImitationSession {
    AudioImitationSession {
        schedule: AudioPhaseSchedule {
            target_s: 0.1,
            gap_s: 0.1,
            attempt_s: 0.1,
            rest_s: 0.1,
        },
        reward: if reward {
            AudioImitationReward {
                enabled: true,
                reward_modulator_ids: vec!["pleasure".into()],
            }
        } else {
            AudioImitationReward::off()
        },
        score: SpectralSequenceScoreConfig {
            sample_rate_hz: 16_000,
            window_size: 256,
            hop_size: 128,
            band_count: 16,
            phase_steps: 1,
            min_frequency_hz: 200,
            max_frequency_hz: 4_000,
            magnitude_floor_db: -90,
            magnitude_ceiling_db: 0,
        },
        body_source_id: "voice-body".into(),
    }
}

fn token() -> ImitationToken {
    ImitationToken {
        clip_id: "m01ae".into(),
        speaker_id: "m01".into(),
        group: "adult_men".into(),
        vowel: "ae".into(),
        sample_rate_hz: 16_000,
        samples: tone(1024),
    }
}

#[test]
fn both_arms_score_the_attempt_and_write_a_row() {
    let mut control = LearningFreeze::new(Stub::new(Some(vec![SensorySourceCount {
        source_id: "voice-body".into(),
        frames_received: 3,
        sequential_frames_received: 0,
    }])));
    let mut data = RecordingRunDataSink::default();
    let report = run_audio_imitation_session(&mut control, &session(false), &[token()], &mut data)
        .expect("session");
    assert!(report.source_count_gap.is_none());
    assert_eq!(report.attempts.len(), 2);
    assert_eq!(report.attempts[0].arm, AudioArm::Trained);
    assert_eq!(report.attempts[1].arm, AudioArm::FrozenMappingsOnly);
    assert!(report
        .attempts
        .iter()
        .all(|row| (0.0..=1.0).contains(&row.score)));
    assert!(report.attempts.iter().all(|row| row.voiced_fraction > 0.0));
    assert_eq!(data.rows_of("audio_imitation_attempts").len(), 2);
    let speakers: BTreeSet<_> = report
        .attempts
        .iter()
        .map(|row| row.speaker.as_str())
        .collect();
    assert_eq!(speakers.len(), 1);
    assert!(matches!(
        &data.rows_of("audio_imitation_attempts")[0][8],
        RunDataValue::Text(path) if path.ends_with("m01ae_trained.wav")
    ));
    assert_eq!(voiced_fraction(&[]), 0.0);
}

#[test]
fn a_second_source_stops_the_run() {
    let mut stub = Stub::new(Some(vec![SensorySourceCount {
        source_id: "voice-body".into(),
        frames_received: 1,
        sequential_frames_received: 0,
    }]));
    stub.inject_second_source = true;
    let mut control = LearningFreeze::new(stub);
    let error = run_audio_imitation_session(
        &mut control,
        &session(false),
        &[token()],
        &mut RecordingRunDataSink::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("mic"), "{error}");
    let raised = raised_foreign_sources(
        "voice-body",
        &[SensorySourceCount {
            source_id: "voice-body".into(),
            frames_received: 1,
            sequential_frames_received: 0,
        }],
        &[SensorySourceCount {
            source_id: "mic".into(),
            frames_received: 2,
            sequential_frames_received: 0,
        }],
    );
    assert_eq!(raised, vec!["mic".to_string()]);
}

#[test]
fn missing_source_counts_are_a_gap_and_the_run_finishes() {
    let mut control = LearningFreeze::new(Stub::new(None));
    let report = run_audio_imitation_session(
        &mut control,
        &session(true),
        &[token()],
        &mut RecordingRunDataSink::default(),
    )
    .expect("gap");
    assert!(report.source_count_gap.unwrap().contains("not exposed"));
    assert_eq!(report.attempts.len(), 2);
}
