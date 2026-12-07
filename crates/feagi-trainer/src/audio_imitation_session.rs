//! One audio-imitation run: held-out clips, two arms, body sound in and out.
//!
//! Phase lengths are whole bursts from [`seconds_to_whole_bursts`](crate::attempt_loop::seconds_to_whole_bursts).
//! The target phase queues PCM on the body's world-sound input. The attempt phase reads the
//! body's output clip since a mark and scores it with [`score_spectral_sequence`](crate::metrics::score_spectral_sequence).
//! The frozen arm uses [`LearningFreezeScope::MappingsOnly`].
//!
//! A second sensory source whose frame count rises during the run stops the run. The burst
//! engine exposes those counts per source, not per cortical area, so any second source counts.
//! When the body cannot read the counts, the report records that gap and the run continues.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audio_imitation::{
    AudioArm, AudioImitationReward, AudioPhase, AudioPhaseBursts, AudioPhaseSchedule,
};
use crate::binding::reward::{AffectChannel, RewardSignal};
use crate::contracts::{
    BackendFingerprint, BackendKind, ConnectomeHash, ContentHash, DatasetAssetId,
    EvaluationProtocolVersion, PluginId, PluginRef, Scorecard, ScorecardId, ScorecardStatus,
    ScorecardVisibility, SplitId,
};
use crate::error::TrainerError;
use crate::metrics::{score_spectral_sequence, SpectralScoreFlag, SpectralSequenceScoreConfig};
use crate::plasticity_freeze::{
    FeagiLearningApi, LearningFreeze, LearningFreezeScope, PlasticityControl,
};
use crate::run_data::{ColumnSpec, RunDataSink, RunDataValue, TableSpec};

/// Metric pack id recorded on an audio-imitation scorecard.
pub const AUDIO_IMITATION_METRIC_PACK_ID: &str = "audio_imitation";

/// One row per finished attempt.
pub const ATTEMPTS_TABLE: &str = "audio_imitation_attempts";

/// Peak at or above which a sample counts as voiced. Same floor as the body output tap.
pub const VOICED_PEAK: f32 = 1e-4;

/// One held-out clip the session presents.
#[derive(Debug, Clone, PartialEq)]
pub struct ImitationToken {
    /// Stable clip id. Used in the scorecard and the wav file name.
    pub clip_id: String,
    /// Speaker id. Every clip of a speaker stays in the held-out list together.
    pub speaker_id: String,
    /// Speaker group name (`adult_men`, `adult_women`, `children`).
    pub group: String,
    /// Vowel code.
    pub vowel: String,
    /// PCM rate of `samples`.
    pub sample_rate_hz: u32,
    /// Target nucleus, mono, in `[-1, 1]`.
    pub samples: Vec<f32>,
}

/// A point on the body's output clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTimeMark {
    /// Burst counter when the mark was taken.
    pub burst: u64,
    /// Samples the body had written when the mark was taken.
    pub output_sample: u64,
}

/// PCM the body produced after a mark.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioOutputClip {
    /// Mono PCM in `[-1, 1]`, oldest first.
    pub samples: Vec<f32>,
    /// Rate of `samples`.
    pub sample_rate_hz: u32,
    /// True when the brain drove audible output in the window.
    pub brain_active: bool,
    /// Start of the returned audio, seconds after the mark. Greater than zero when the
    /// body no longer holds the samples just after the mark.
    pub start_s: f64,
    /// End of the returned audio, seconds after the mark.
    pub end_s: f64,
}

/// Cumulative sensory frames from one source, as the burst engine reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensorySourceCount {
    /// Source id. Payloads without one use the engine's unknown bucket.
    pub source_id: String,
    /// Frames on the merge path.
    pub frames_received: u64,
    /// Frames on the ordered/audio sequential path.
    pub sequential_frames_received: u64,
}

impl SensorySourceCount {
    fn total(&self) -> u64 {
        self.frames_received
            .saturating_add(self.sequential_frames_received)
    }
}

/// What the session needs from a body. Tests use a stub.
pub trait AudioImitationBody: FeagiLearningApi {
    /// Live burst frequency in hertz.
    fn burst_frequency_hz(&mut self) -> Result<f64, TrainerError>;
    /// Current burst counter.
    fn burst_count(&mut self) -> Result<u64, TrainerError>;
    /// Block until `burst_count` is at least `burst`.
    fn wait_until_burst(&mut self, burst: u64) -> Result<(), TrainerError>;
    /// Queue mono PCM for the ear to mix in on the next hops.
    fn queue_world_sound(&mut self, pcm: &[f32], sample_rate_hz: u32) -> Result<(), TrainerError>;
    /// Drop any PCM still queued.
    fn clear_world_sound(&mut self) -> Result<(), TrainerError>;
    /// Mark the output clock now.
    fn mark_output(&mut self) -> Result<AudioTimeMark, TrainerError>;
    /// Output from `mark` to now.
    fn output_clip_since(&mut self, mark: &AudioTimeMark) -> Result<AudioOutputClip, TrainerError>;
    /// Write one attempt wav. Returns the path that was written.
    fn write_attempt_wav(
        &mut self,
        file_name: &str,
        pcm: &[f32],
        sample_rate_hz: u32,
    ) -> Result<String, TrainerError>;
    /// Per-source frame counts. `None` when the engine does not expose them.
    fn sensory_sources(&mut self) -> Result<Option<Vec<SensorySourceCount>>, TrainerError>;
    /// One reward signal on the trained arm, when reward is enabled.
    fn deliver_reward(
        &mut self,
        modulator_ids: &[String],
        signal: &RewardSignal,
    ) -> Result<(), TrainerError>;
}

/// Caller-supplied settings for one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioImitationSession {
    /// Phase lengths in seconds.
    pub schedule: AudioPhaseSchedule,
    /// Reward. Off unless `enabled` is set.
    pub reward: AudioImitationReward,
    /// Spectral comparison. Its sample rate must be the token rate.
    pub score: SpectralSequenceScoreConfig,
    /// Source id allowed to publish sensory frames during the run.
    pub body_source_id: String,
}

/// One attempt row.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioAttemptRow {
    /// Clip id.
    pub clip_id: String,
    /// Speaker id.
    pub speaker: String,
    /// Speaker group.
    pub group: String,
    /// Vowel code.
    pub vowel: String,
    /// Trained or frozen mappings.
    pub arm: AudioArm,
    /// Spectral score in `[0, 1]`.
    pub score: f64,
    /// Score flags, stable order.
    pub flags: Vec<SpectralScoreFlag>,
    /// Fraction of attempt samples at or above [`VOICED_PEAK`].
    pub voiced_fraction: f64,
    /// Path of the attempt wav.
    pub attempt_wav_path: String,
}

/// Result of both arms.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioImitationSessionReport {
    /// One row per attempt, trained arm first.
    pub attempts: Vec<AudioAttemptRow>,
    /// Set when per-source counts could not be read. The run still finished.
    pub source_count_gap: Option<String>,
}

/// Sources other than `body_source_id` whose combined frame count rose.
pub fn raised_foreign_sources(
    body_source_id: &str,
    baseline: &[SensorySourceCount],
    now: &[SensorySourceCount],
) -> Vec<String> {
    let base_total = |id: &str| {
        baseline
            .iter()
            .find(|row| row.source_id == id)
            .map(SensorySourceCount::total)
            .unwrap_or(0)
    };
    let mut raised = Vec::new();
    for row in now {
        if row.source_id == body_source_id {
            continue;
        }
        if row.total() > base_total(&row.source_id) {
            raised.push(row.source_id.clone());
        }
    }
    raised.sort();
    raised
}

/// Fraction of samples at or above [`VOICED_PEAK`]. Empty audio is 0.
pub fn voiced_fraction(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let voiced = samples
        .iter()
        .filter(|sample| sample.abs() >= VOICED_PEAK)
        .count();
    voiced as f64 / samples.len() as f64
}

/// Columns of [`ATTEMPTS_TABLE`].
pub fn audio_imitation_attempts_spec() -> TableSpec {
    TableSpec {
        name: ATTEMPTS_TABLE.to_string(),
        description: "One row per audio-imitation attempt.".to_string(),
        columns: vec![
            ColumnSpec::unitless("clip_id", "Held-out clip id."),
            ColumnSpec::unitless("speaker", "Speaker id."),
            ColumnSpec::unitless("group", "Speaker group."),
            ColumnSpec::unitless("vowel", "Vowel code."),
            ColumnSpec::unitless("arm", "trained or frozen_mappings_only."),
            ColumnSpec::unitless("score", "Spectral match in [0, 1]."),
            ColumnSpec::unitless("flags", "Comma-separated score flags, or empty."),
            ColumnSpec::unitless(
                "voiced_fraction",
                "Fraction of attempt samples at or above the audible peak.",
            ),
            ColumnSpec::unitless("attempt_wav_path", "Path of the attempt wav."),
        ],
    }
}

/// Scorecard for one finished session. The mean score is the metric. Rows are the table.
pub fn audio_imitation_scorecard(
    scorecard_id: &str,
    connectome_hash: &str,
    genome_schema_version: u32,
    split_id: &str,
    dataset_asset_id: &str,
    dataset_content_hash: &str,
    attempts: &[AudioAttemptRow],
) -> Scorecard {
    let version = env!("CARGO_PKG_VERSION");
    let mean = if attempts.is_empty() {
        0.0
    } else {
        attempts.iter().map(|row| row.score).sum::<f64>() / attempts.len() as f64
    };
    let mut metrics = std::collections::BTreeMap::new();
    metrics.insert("mean_score".to_string(), mean);
    metrics.insert("attempts".to_string(), attempts.len() as f64);
    Scorecard {
        schema_version: crate::contracts::scorecard::SCHEMA_VERSION,
        scorecard_id: ScorecardId(scorecard_id.to_string()),
        connectome_hash: ConnectomeHash(connectome_hash.to_string()),
        genome_version_id: None,
        genome_schema_version: Some(genome_schema_version),
        dataset_asset_id: DatasetAssetId(dataset_asset_id.to_string()),
        dataset_version: "1".to_string(),
        dataset_content_hash: ContentHash(dataset_content_hash.to_string()),
        evaluation_protocol_version: EvaluationProtocolVersion(
            crate::contracts::run_spec::AUDIO_IMITATION_EVALUATION_PROTOCOL.to_string(),
        ),
        metric_pack: PluginRef {
            id: PluginId(AUDIO_IMITATION_METRIC_PACK_ID.to_string()),
            version: version.to_string(),
        },
        split_id: SplitId(split_id.to_string()),
        backend_fingerprint: BackendFingerprint {
            backend: BackendKind::Cpu,
            descriptor: "desktop-cpu".to_string(),
            quantization: None,
            trainer_version: version.to_string(),
            feagi_core_version: version.to_string(),
        },
        metrics,
        class_breakdown: Vec::new(),
        confusion: None,
        metric_stats: None,
        status: ScorecardStatus::SelfReported,
        visibility: ScorecardVisibility::Local,
        skip: None,
        elapsed_ms: None,
        sample_draw_seed: None,
        verdict: None,
        metadata: std::collections::BTreeMap::new(),
    }
}

/// Runs every held-out token on the trained arm, then on the mappings-only frozen arm.
pub fn run_audio_imitation_session<B: AudioImitationBody>(
    control: &mut LearningFreeze<B>,
    session: &AudioImitationSession,
    tokens: &[ImitationToken],
    data: &mut dyn RunDataSink,
) -> Result<AudioImitationSessionReport, TrainerError> {
    if tokens.is_empty() {
        return Err(TrainerError::Config(
            "audio imitation needs at least one held-out clip".to_string(),
        ));
    }
    if session.body_source_id.trim().is_empty() {
        return Err(TrainerError::Config(
            "body_source_id must name the source allowed to publish sensory frames".to_string(),
        ));
    }
    session.reward.validate()?;
    if control.frozen_count() > 0 {
        return Err(TrainerError::Runtime(
            "learning is already frozen".to_string(),
        ));
    }
    for token in tokens {
        if token.clip_id.trim().is_empty()
            || token.clip_id.contains('/')
            || token.clip_id.contains('\\')
        {
            return Err(TrainerError::Config(format!(
                "clip id '{}' cannot be used as a wav file name",
                token.clip_id
            )));
        }
        if token.sample_rate_hz != session.score.sample_rate_hz {
            return Err(TrainerError::Config(format!(
                "clip {} is {} Hz and the spectral score is {} Hz",
                token.clip_id, token.sample_rate_hz, session.score.sample_rate_hz
            )));
        }
    }
    let frequency_hz = control.api_mut().burst_frequency_hz()?;
    let bursts = session.schedule.to_bursts(frequency_hz)?;
    let baseline = control.api_mut().sensory_sources()?;
    let source_count_gap = baseline.as_ref().map_or_else(
        || {
            Some(
                "per-source sensory frame counts are not exposed, so a second source cannot be detected"
                    .to_string(),
            )
        },
        |_| None,
    );
    data.declare_table(&audio_imitation_attempts_spec());
    let mut attempts = Vec::new();
    let arm = ArmCtx {
        session,
        tokens,
        bursts,
        baseline: baseline.as_deref(),
    };
    run_arm(control, AudioArm::Trained, &arm, &mut attempts, data)?;
    let previous = control.scope();
    control.set_scope(LearningFreezeScope::MappingsOnly)?;
    if let Err(error) = control.freeze() {
        let _ = control.set_scope(previous);
        return Err(error);
    }
    let ran = run_arm(
        control,
        AudioArm::FrozenMappingsOnly,
        &arm,
        &mut attempts,
        data,
    );
    let restored = control.restore();
    let scoped = control.set_scope(previous);
    finish(ran, restored, scoped)?;
    Ok(AudioImitationSessionReport {
        attempts,
        source_count_gap,
    })
}

struct ArmCtx<'a> {
    session: &'a AudioImitationSession,
    tokens: &'a [ImitationToken],
    bursts: AudioPhaseBursts,
    baseline: Option<&'a [SensorySourceCount]>,
}

fn run_arm<B: AudioImitationBody>(
    control: &mut LearningFreeze<B>,
    arm: AudioArm,
    ctx: &ArmCtx<'_>,
    attempts: &mut Vec<AudioAttemptRow>,
    data: &mut dyn RunDataSink,
) -> Result<(), TrainerError> {
    let session = ctx.session;
    for token in ctx.tokens {
        check_sources(control.api_mut(), &session.body_source_id, ctx.baseline)?;
        control
            .api_mut()
            .queue_world_sound(&token.samples, token.sample_rate_hz)?;
        advance(control.api_mut(), ctx.bursts.target, AudioPhase::Target)?;
        control.api_mut().clear_world_sound()?;
        advance(control.api_mut(), ctx.bursts.gap, AudioPhase::Gap)?;
        let mark = control.api_mut().mark_output()?;
        advance(control.api_mut(), ctx.bursts.attempt, AudioPhase::Attempt)?;
        let clip = control.api_mut().output_clip_since(&mark)?;
        let voiced = voiced_fraction(&clip.samples);
        let attempt_pcm =
            resample_linear(&clip.samples, clip.sample_rate_hz, token.sample_rate_hz)?;
        let scored = match score_spectral_sequence(
            &session.score,
            &token.samples,
            &attempt_pcm,
            clip.brain_active,
        ) {
            Ok(score) => score,
            Err(TrainerError::Evaluation(message))
                if message.contains("empty") || message.contains("shorter than one hop") =>
            {
                crate::metrics::SpectralSequenceScore {
                    score: 0.0,
                    distance: 0.0,
                    silence_distance: 0.0,
                    flags: vec![SpectralScoreFlag::SilentAttempt],
                }
            }
            Err(error) => return Err(error),
        };
        if arm == AudioArm::Trained && session.reward.enabled {
            control.api_mut().deliver_reward(
                &session.reward.reward_modulator_ids,
                &RewardSignal {
                    channel: AffectChannel::Pleasure,
                    magnitude: scored.score,
                },
            )?;
        }
        let file_name = format!("{}_{}.wav", token.clip_id, arm_file(arm));
        let attempt_wav_path =
            control
                .api_mut()
                .write_attempt_wav(&file_name, &clip.samples, clip.sample_rate_hz)?;
        let flags = scored
            .flags
            .iter()
            .map(|flag| match flag {
                SpectralScoreFlag::SilentAttempt => "silent_attempt",
                SpectralScoreFlag::NotBrainDriven => "not_brain_driven",
            })
            .collect::<Vec<_>>()
            .join(",");
        let row = AudioAttemptRow {
            clip_id: token.clip_id.clone(),
            speaker: token.speaker_id.clone(),
            group: token.group.clone(),
            vowel: token.vowel.clone(),
            arm,
            score: scored.score,
            flags: scored.flags.clone(),
            voiced_fraction: voiced,
            attempt_wav_path: attempt_wav_path.clone(),
        };
        data.row(
            ATTEMPTS_TABLE,
            &[
                RunDataValue::text(&row.clip_id),
                RunDataValue::text(&row.speaker),
                RunDataValue::text(&row.group),
                RunDataValue::text(&row.vowel),
                RunDataValue::text(arm_file(arm)),
                RunDataValue::Float(row.score),
                RunDataValue::text(&flags),
                RunDataValue::Float(row.voiced_fraction),
                RunDataValue::text(&row.attempt_wav_path),
            ],
        );
        attempts.push(row);
        advance(control.api_mut(), ctx.bursts.rest, AudioPhase::Rest)?;
    }
    Ok(())
}

fn arm_file(arm: AudioArm) -> &'static str {
    match arm {
        AudioArm::Trained => "trained",
        AudioArm::FrozenMappingsOnly => "frozen_mappings_only",
    }
}

fn check_sources<B: AudioImitationBody>(
    body: &mut B,
    body_source_id: &str,
    baseline: Option<&[SensorySourceCount]>,
) -> Result<(), TrainerError> {
    let Some(baseline) = baseline else {
        return Ok(());
    };
    let Some(now) = body.sensory_sources()? else {
        return Err(TrainerError::Runtime(
            "per-source sensory frame counts disappeared during the run".to_string(),
        ));
    };
    let raised = raised_foreign_sources(body_source_id, baseline, &now);
    if raised.is_empty() {
        return Ok(());
    }
    Err(TrainerError::Runtime(format!(
        "a second source published sensory frames during the audio-imitation run ({}); the body source is {body_source_id}. Counts are per source, not per hearing area",
        raised.join(", ")
    )))
}

fn advance<B: AudioImitationBody>(
    body: &mut B,
    bursts: u32,
    phase: AudioPhase,
) -> Result<(), TrainerError> {
    let start = body.burst_count()?;
    let target = start.checked_add(u64::from(bursts)).ok_or_else(|| {
        TrainerError::Runtime(format!(
            "{phase:?} burst target overflows from {start} + {bursts}"
        ))
    })?;
    body.wait_until_burst(target)?;
    let now = body.burst_count()?;
    if now < target {
        return Err(TrainerError::Runtime(format!(
            "{phase:?} needed burst {target} and the counter is {now}"
        )));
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

/// Linear resample. Rates must be non-zero. An empty input stays empty.
pub fn resample_linear(input: &[f32], from_hz: u32, to_hz: u32) -> Result<Vec<f32>, TrainerError> {
    if from_hz == 0 || to_hz == 0 {
        return Err(TrainerError::Config("sample rate is 0".to_string()));
    }
    if input.is_empty() || from_hz == to_hz {
        return Ok(input.to_vec());
    }
    let out_len = ((input.len() as f64) * f64::from(to_hz) / f64::from(from_hz)).round() as usize;
    if out_len == 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(out_len);
    let scale = f64::from(from_hz) / f64::from(to_hz);
    let last = input.len() - 1;
    for index in 0..out_len {
        let position = index as f64 * scale;
        let left = (position.floor() as usize).min(last);
        let right = (left + 1).min(last);
        let frac = (position - left as f64) as f32;
        out.push(input[left] * (1.0 - frac) + input[right] * frac);
    }
    Ok(out)
}

/// Writes 16-bit mono PCM. `path`'s parent must exist.
pub fn write_pcm16_wav(
    path: &Path,
    samples: &[f32],
    sample_rate_hz: u32,
) -> Result<(), TrainerError> {
    if sample_rate_hz == 0 {
        return Err(TrainerError::Config(
            "attempt wav sample rate is 0".to_string(),
        ));
    }
    let mut data = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        data.extend_from_slice(&value.to_le_bytes());
    }
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate_hz.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate_hz * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend(data);
    std::fs::write(path, bytes)
        .map_err(|error| TrainerError::Io(format!("writing {}: {error}", path.display())))
}
