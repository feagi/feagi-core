//! Spectral-sequence acceptance on synthesised formant-like vowels.

use feagi_trainer::metrics::{
    score_spectral_sequence, SpectralScoreFlag, SpectralSequenceScoreConfig,
};

fn config() -> SpectralSequenceScoreConfig {
    SpectralSequenceScoreConfig {
        sample_rate_hz: 16_000,
        window_size: 256,
        hop_size: 128,
        band_count: 16,
        phase_steps: 1,
        min_frequency_hz: 200,
        max_frequency_hz: 4_000,
        magnitude_floor_db: -90,
        magnitude_ceiling_db: 0,
    }
}

fn band_hz(index: usize, count: usize) -> f64 {
    let min = 200.0_f64;
    let max = 4_000.0_f64;
    let octaves = (max / min).ln();
    min * ((index as f64 + 0.5) / count as f64 * octaves).exp()
}

/// Sum of sinusoids. `lead` leading zeros shift the vowel by whole hops.
fn pcm(parts: &[(f64, f64)], length: usize, lead: usize) -> Vec<f32> {
    let rate = 16_000.0_f64;
    let mut samples = vec![0.0_f32; lead + length];
    for index in 0..length {
        let time = index as f64 / rate;
        let mut value = 0.0_f64;
        for (hertz, amplitude) in parts {
            value += amplitude * (2.0 * std::f64::consts::PI * hertz * time).sin();
        }
        samples[lead + index] = value as f32;
    }
    samples
}

fn vowel(peaks: &[usize], length: usize, lead: usize) -> Vec<f32> {
    let count = 16;
    let mut parts = Vec::with_capacity(count);
    for band in 0..count {
        let amplitude = if peaks.contains(&band) { 0.08 } else { 0.015 };
        parts.push((band_hz(band, count), amplitude));
    }
    pcm(&parts, length, lead)
}

fn flat(length: usize) -> Vec<f32> {
    let count = 16;
    let parts: Vec<(f64, f64)> = (0..count)
        .map(|band| (band_hz(band, count), 0.02))
        .collect();
    pcm(&parts, length, 0)
}

#[test]
fn identical_is_one_silence_is_zero_and_gain_stays_within_two_hundredths() {
    let settings = config();
    let target = flat(3968);
    let identical = score_spectral_sequence(&settings, &target, &target, true).expect("score");
    assert_eq!(identical.score, 1.0);
    assert!(identical.flags.is_empty());

    let silence = vec![0.0_f32; target.len()];
    let silent = score_spectral_sequence(&settings, &target, &silence, true).expect("silence");
    assert_eq!(silent.score, 0.0);
    assert_eq!(silent.flags, vec![SpectralScoreFlag::SilentAttempt]);

    let unmarked = score_spectral_sequence(&settings, &target, &target, false).expect("flag");
    assert_eq!(unmarked.score, 0.0);
    assert_eq!(unmarked.flags, vec![SpectralScoreFlag::NotBrainDriven]);

    for decibels in [10.0_f64, -10.0] {
        let scale = 10.0_f64.powf(decibels / 20.0) as f32;
        let gained: Vec<f32> = target.iter().map(|sample| sample * scale).collect();
        let scored = score_spectral_sequence(&settings, &target, &gained, true).expect("gain");
        assert!(
            (scored.score - 1.0).abs() <= 0.02,
            "{decibels} dB score {}",
            scored.score
        );
    }
}

#[test]
fn same_vowel_pairs_rank_above_different_vowel_pairs() {
    let settings = config();
    let peaks: [&[usize]; 6] = [
        &[1, 6, 12],
        &[2, 8, 14],
        &[3, 9, 13],
        &[0, 7, 11],
        &[4, 10, 15],
        &[5, 8, 12],
    ];
    let length = 3968;
    let lead = 256;
    let originals: Vec<Vec<f32>> = peaks.iter().map(|peak| vowel(peak, length, 0)).collect();
    let shifted: Vec<Vec<f32>> = peaks.iter().map(|peak| vowel(peak, length, lead)).collect();
    let mut wins = 0u32;
    let mut total = 0u32;
    for (index, original) in originals.iter().enumerate() {
        let same =
            score_spectral_sequence(&settings, original, &shifted[index], true).expect("same");
        for (other_index, other) in originals.iter().enumerate() {
            if other_index == index {
                continue;
            }
            let different =
                score_spectral_sequence(&settings, original, other, true).expect("different");
            total += 1;
            if same.score > different.score {
                wins += 1;
            }
        }
    }
    let fraction = f64::from(wins) / f64::from(total);
    assert!(
        fraction >= 0.90,
        "same-vowel pairs ranked above different-vowel pairs on {wins}/{total} ({fraction})"
    );
}
