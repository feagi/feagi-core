//! Spectral-sequence score.
//!
//! Each frame is a log-frequency magnitude vector from `feagi_sensorimotor`'s
//! [`AudioSpectrumAnalyzer`](feagi_sensorimotor::data_types::processing::AudioSpectrumAnalyzer).
//! The band count is `band_count`. A frame is mean-centered and L2-normalised so a uniform
//! gain, inside the analyser floor and ceiling, does not change it.
//!
//! The attempt is scored by a same-length slide, not DTW: this crate has no sequence metric,
//! and DTW would need step costs this score does not take. `d` is the minimum mean per-frame
//! L2. `d_silence` is that distance from the target to an all-zero sequence of the same
//! length. `score = clamp(1 - d / d_silence, 0, 1)`. A silent attempt, or an attempt flagged
//! not brain-driven, scores 0 and sets the matching flag.

use feagi_sensorimotor::data_types::processing::AudioSpectrumAnalyzer;
use feagi_sensorimotor::data_types::{AudioSpectrumFrame, AudioSpectrumProperties};
use serde::{Deserialize, Serialize};

use crate::error::TrainerError;

/// Why a match was forced to zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpectralScoreFlag {
    /// Every analyser frame of the attempt is silent (magnitude 0).
    SilentAttempt,
    /// The caller flagged the attempt as not produced by the brain.
    NotBrainDriven,
}

/// Analyser settings for one score. Every field is required. Bands are logarithmic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpectralSequenceScoreConfig {
    /// PCM sample rate in hertz.
    pub sample_rate_hz: u32,
    /// FFT length in samples. Must be a power of two the analyser accepts.
    pub window_size: u32,
    /// Samples per frame. At most half the window.
    pub hop_size: u32,
    /// Log-frequency band count. This is the analyser column count.
    pub band_count: u32,
    /// Phase bins the analyser registers. The score uses magnitudes only.
    pub phase_steps: u32,
    /// Lowest band edge in hertz. Must be above 0.
    pub min_frequency_hz: u32,
    /// Highest band edge in hertz. Must be at or below Nyquist.
    pub max_frequency_hz: u32,
    /// Analyser magnitude floor in decibels.
    pub magnitude_floor_db: i32,
    /// Analyser magnitude ceiling in decibels. Must be above the floor.
    pub magnitude_ceiling_db: i32,
}

/// One comparison of a labelled target segment with an attempt window.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectralSequenceScore {
    /// Match in `[0, 1]`. Zero when a flag is set.
    pub score: f64,
    /// Best sliding distance. Zero when a flag is set and the distance was not used.
    pub distance: f64,
    /// Distance from the target to silence. Zero when a flag is set and it was not used.
    pub silence_distance: f64,
    /// Flags that forced the score to zero, in a stable order.
    pub flags: Vec<SpectralScoreFlag>,
}

/// Scores `attempt` against `target`. Both are mono PCM in `[-1, 1]` at `config`'s rate.
pub fn score_spectral_sequence(
    config: &SpectralSequenceScoreConfig,
    target: &[f32],
    attempt: &[f32],
    brain_driven: bool,
) -> Result<SpectralSequenceScore, TrainerError> {
    let properties = properties(config)?;
    let target_frames = analyse(&properties, target, "target")?;
    let attempt_frames = analyse(&properties, attempt, "attempt")?;
    let mut flags = Vec::new();
    if is_silent(&attempt_frames) {
        flags.push(SpectralScoreFlag::SilentAttempt);
    }
    if !brain_driven {
        flags.push(SpectralScoreFlag::NotBrainDriven);
    }
    if !flags.is_empty() {
        return Ok(SpectralSequenceScore {
            score: 0.0,
            distance: 0.0,
            silence_distance: 0.0,
            flags,
        });
    }
    let target_features = features(&target_frames);
    let attempt_features = features(&attempt_frames);
    if attempt_features.len() < target_features.len() {
        return Err(TrainerError::Evaluation(format!(
            "attempt has {} frames and the target has {}; the attempt window must cover the target",
            attempt_features.len(),
            target_features.len()
        )));
    }
    let distance = sliding_distance(&target_features, &attempt_features);
    let silence_distance = silence_distance(&target_features);
    if silence_distance == 0.0 {
        return Err(TrainerError::Evaluation(
            "target segment is silent, so the silence distance is zero".to_string(),
        ));
    }
    let score = (1.0 - distance / silence_distance).clamp(0.0, 1.0);
    Ok(SpectralSequenceScore {
        score,
        distance,
        silence_distance,
        flags,
    })
}

fn properties(
    config: &SpectralSequenceScoreConfig,
) -> Result<AudioSpectrumProperties, TrainerError> {
    AudioSpectrumProperties::new_logarithmic(
        config.sample_rate_hz,
        config.window_size,
        config.hop_size,
        config.band_count,
        config.phase_steps,
        config.min_frequency_hz,
        config.max_frequency_hz,
        config.magnitude_floor_db,
        config.magnitude_ceiling_db,
    )
    .map_err(|error| TrainerError::Config(format!("spectral score analyser: {error}")))
}

fn analyse(
    properties: &AudioSpectrumProperties,
    pcm: &[f32],
    label: &str,
) -> Result<Vec<AudioSpectrumFrame>, TrainerError> {
    if pcm.is_empty() {
        return Err(TrainerError::Evaluation(format!(
            "{label} recording is empty"
        )));
    }
    if pcm.iter().any(|sample| !sample.is_finite()) {
        return Err(TrainerError::Evaluation(format!(
            "{label} recording has a non-finite sample"
        )));
    }
    let mut analyser = AudioSpectrumAnalyzer::new(*properties)
        .map_err(|error| TrainerError::Config(format!("spectral score analyser: {error}")))?;
    let frames = analyser
        .push_samples(pcm)
        .map_err(|error| TrainerError::Evaluation(format!("{label} spectrum: {error}")))?;
    if frames.is_empty() {
        return Err(TrainerError::Evaluation(format!(
            "{label} recording is shorter than one hop"
        )));
    }
    Ok(frames)
}

fn is_silent(frames: &[AudioSpectrumFrame]) -> bool {
    frames.iter().all(|frame| {
        frame
            .get_magnitudes()
            .iter()
            .all(|magnitude| *magnitude == 0.0)
    })
}

fn features(frames: &[AudioSpectrumFrame]) -> Vec<Vec<f64>> {
    frames
        .iter()
        .map(|frame| normalise(frame.get_magnitudes()))
        .collect()
}

/// Mean-center, then L2-normalise. A flat frame, including silence, stays the zero vector.
fn normalise(magnitudes: &[f32]) -> Vec<f64> {
    let values: Vec<f64> = magnitudes.iter().map(|value| f64::from(*value)).collect();
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let centered: Vec<f64> = values.iter().map(|value| value - mean).collect();
    let norm = centered
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    if norm == 0.0 {
        return vec![0.0; values.len()];
    }
    centered.into_iter().map(|value| value / norm).collect()
}

fn sliding_distance(target: &[Vec<f64>], attempt: &[Vec<f64>]) -> f64 {
    let last = attempt.len() - target.len();
    let mut best = f64::MAX;
    for offset in 0..=last {
        let distance = mean_l2(target, attempt, offset);
        if distance < best {
            best = distance;
        }
    }
    best
}

fn silence_distance(target: &[Vec<f64>]) -> f64 {
    let zeros = vec![0.0; target[0].len()];
    let mut sum = 0.0;
    for frame in target {
        sum += l2(frame, &zeros);
    }
    sum / target.len() as f64
}

fn mean_l2(target: &[Vec<f64>], attempt: &[Vec<f64>], offset: usize) -> f64 {
    let mut sum = 0.0;
    for (index, frame) in target.iter().enumerate() {
        sum += l2(frame, &attempt[offset + index]);
    }
    sum / target.len() as f64
}

fn l2(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(a, b)| {
            let delta = a - b;
            delta * delta
        })
        .sum::<f64>()
        .sqrt()
}
