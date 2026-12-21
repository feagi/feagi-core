//! Splits a recording into log-frequency magnitudes, frame by frame.
//!
//! Every hop, the last window of samples is weighted with a Hann window and goes through an FFT.
//! Each band sums the energy of the FFT bins whose center frequency falls in it. A band narrower
//! than one bin holds no bin center, so it takes the whole bin nearest its own center. Bins are
//! assigned to bands, never interpolated. A band's magnitude runs from 0 at the floor to 1 at the
//! ceiling.

use std::collections::VecDeque;
use std::f64::consts::PI;

use crate::error::TrainerError;
use crate::metrics::spectral_sequence::SpectralSequenceScoreConfig;

const MIN_WINDOW_SIZE: u32 = 4;
const MAX_WINDOW_SIZE: u32 = 8192;
const MAX_PHASE_STEPS: u32 = 256;
const MAX_BAND_COUNT: u32 = 4097;

/// The magnitude of every band in one frame, each from 0 to 1.
pub(crate) type BandMagnitudes = Vec<f32>;

/// Refuses settings the analyser can't work with.
pub(crate) fn check_settings(config: &SpectralSequenceScoreConfig) -> Result<(), TrainerError> {
    let bad = |message: String| {
        Err(TrainerError::Config(format!(
            "spectral score analyser: {message}"
        )))
    };
    if config.sample_rate_hz == 0 {
        return bad("Audio sample rate must be greater than 0 Hz".to_string());
    }
    if !config.window_size.is_power_of_two()
        || !(MIN_WINDOW_SIZE..=MAX_WINDOW_SIZE).contains(&config.window_size)
    {
        return bad(format!(
            "Audio window size {} must be a power of two between {MIN_WINDOW_SIZE} and {MAX_WINDOW_SIZE}",
            config.window_size
        ));
    }
    if config.hop_size == 0 || config.hop_size > config.window_size / 2 {
        return bad(format!(
            "Audio hop of {} samples must be between 1 and half the {}-sample window. \
             Raise the window size or the burst rate.",
            config.hop_size, config.window_size
        ));
    }
    if config.phase_steps == 0 || config.phase_steps > MAX_PHASE_STEPS {
        return bad(format!(
            "Audio phase steps {} must be between 1 and {MAX_PHASE_STEPS}",
            config.phase_steps
        ));
    }
    if config.magnitude_floor_db >= config.magnitude_ceiling_db {
        return bad(format!(
            "Audio magnitude floor {} dB must be below the ceiling {} dB",
            config.magnitude_floor_db, config.magnitude_ceiling_db
        ));
    }
    if config.band_count == 0 || config.band_count > MAX_BAND_COUNT {
        return bad(format!(
            "Audio column count {} must be between 1 and {MAX_BAND_COUNT}",
            config.band_count
        ));
    }
    if config.min_frequency_hz == 0 {
        return bad("Logarithmic audio minimum frequency must be above 0 Hz".to_string());
    }
    if config.min_frequency_hz >= config.max_frequency_hz {
        return bad(format!(
            "Audio minimum frequency {} Hz must be below the maximum {} Hz",
            config.min_frequency_hz, config.max_frequency_hz
        ));
    }
    let nyquist = config.sample_rate_hz / 2;
    if config.max_frequency_hz > nyquist {
        return bad(format!(
            "Audio maximum frequency {} Hz is above Nyquist ({nyquist} Hz) for a {} Hz sample rate",
            config.max_frequency_hz, config.sample_rate_hz
        ));
    }
    Ok(())
}

/// In-place iterative radix-2 complex FFT.
#[derive(Debug, Clone)]
struct RadixTwoFft {
    size: usize,
    cos_table: Vec<f32>,
    sin_table: Vec<f32>,
    bit_reverse: Vec<usize>,
}

impl RadixTwoFft {
    /// `size` is a power of two of at least 2.
    fn new(size: usize) -> Self {
        let half = size / 2;
        let mut cos_table = Vec::with_capacity(half);
        let mut sin_table = Vec::with_capacity(half);
        for index in 0..half {
            let angle = 2.0 * PI * index as f64 / size as f64;
            cos_table.push(angle.cos() as f32);
            sin_table.push(angle.sin() as f32);
        }
        let bits = size.trailing_zeros();
        let bit_reverse = (0..size)
            .map(|index| index.reverse_bits() >> (usize::BITS - bits))
            .collect();
        Self {
            size,
            cos_table,
            sin_table,
            bit_reverse,
        }
    }

    /// X[k] = sum x[n] e^{-2 pi i k n / N}
    fn forward(&self, re: &mut [f32], im: &mut [f32]) {
        let n = self.size;
        for index in 0..n {
            let swapped = self.bit_reverse[index];
            if swapped > index {
                re.swap(index, swapped);
                im.swap(index, swapped);
            }
        }
        let mut length = 2;
        while length <= n {
            let half = length / 2;
            let stride = n / length;
            for start in (0..n).step_by(length) {
                for offset in 0..half {
                    let twiddle = offset * stride;
                    let w_re = self.cos_table[twiddle];
                    let w_im = -self.sin_table[twiddle];
                    let upper = start + offset;
                    let lower = upper + half;
                    let t_re = re[lower] * w_re - im[lower] * w_im;
                    let t_im = re[lower] * w_im + im[lower] * w_re;
                    re[lower] = re[upper] - t_re;
                    im[lower] = im[upper] - t_im;
                    re[upper] += t_re;
                    im[upper] += t_im;
                }
            }
            length *= 2;
        }
    }
}

/// Periodic Hann window, so overlapping frames tile without a seam.
fn periodic_hann(size: usize) -> Vec<f32> {
    (0..size)
        .map(|n| (0.5 - 0.5 * (2.0 * PI * n as f64 / size as f64).cos()) as f32)
        .collect()
}

/// The bands of the analyser on the FFT's bins.
#[derive(Debug, Clone, Copy)]
struct BandLayout {
    min_hz: f64,
    max_hz: f64,
    bands: usize,
    bins: usize,
    bin_width_hz: f64,
}

impl BandLayout {
    fn new(config: &SpectralSequenceScoreConfig) -> Self {
        Self {
            min_hz: f64::from(config.min_frequency_hz),
            max_hz: f64::from(config.max_frequency_hz),
            bands: config.band_count as usize,
            bins: config.window_size as usize / 2 + 1,
            bin_width_hz: f64::from(config.sample_rate_hz) / f64::from(config.window_size),
        }
    }

    /// The width of all bands together on the log-frequency axis.
    fn log_width(&self) -> f64 {
        (self.max_hz / self.min_hz).ln()
    }

    /// The band each FFT bin feeds, `None` when the bin is outside the range.
    fn band_of_each_bin(&self) -> Vec<Option<usize>> {
        (0..self.bins)
            .map(|bin| {
                let frequency = bin as f64 * self.bin_width_hz;
                if frequency < self.min_hz || frequency > self.max_hz {
                    return None;
                }
                let position = (frequency / self.min_hz).ln() / self.log_width();
                Some(((position * self.bands as f64) as usize).min(self.bands - 1))
            })
            .collect()
    }

    /// The FFT bin nearest the center of each band on the log-frequency axis.
    fn center_bin_of_each_band(&self) -> Vec<usize> {
        (0..self.bands)
            .map(|band| {
                let place = (band as f64 + 0.5) / self.bands as f64;
                let center = self.min_hz * (place * self.log_width()).exp();
                let bin = (center / self.bin_width_hz).round() as usize;
                bin.min(self.bins - 1)
            })
            .collect()
    }
}

fn magnitude_from_amplitude(amplitude: f32, config: &SpectralSequenceScoreConfig) -> f32 {
    if amplitude <= 0.0 {
        return 0.0;
    }
    let floor = config.magnitude_floor_db as f32;
    let ceiling = config.magnitude_ceiling_db as f32;
    let level_db = 20.0 * amplitude.log10();
    ((level_db - floor) / (ceiling - floor)).clamp(0.0, 1.0)
}

/// Turns samples into band magnitudes, one frame for every hop.
#[derive(Debug, Clone)]
pub(crate) struct LogSpectrumAnalyser {
    config: SpectralSequenceScoreConfig,
    fft: RadixTwoFft,
    window: Vec<f32>,
    /// The last window of samples, oldest first. Starts as silence.
    history: VecDeque<f32>,
    samples_since_frame: usize,
    /// Turns the size of an FFT bin into the amplitude of a sine at that bin.
    amplitude_scale: f32,
    band_of_bin: Vec<Option<usize>>,
    /// The one bin a band takes when no bin center falls in it.
    lone_bin_of_band: Vec<Option<usize>>,
    band_energy: Vec<f32>,
    scratch_re: Vec<f32>,
    scratch_im: Vec<f32>,
}

impl LogSpectrumAnalyser {
    /// Checks the settings and builds an analyser that has heard only silence.
    pub(crate) fn new(config: &SpectralSequenceScoreConfig) -> Result<Self, TrainerError> {
        check_settings(config)?;
        let size = config.window_size as usize;
        let window = periodic_hann(size);
        let window_sum: f32 = window.iter().sum();
        let layout = BandLayout::new(config);
        let band_of_bin = layout.band_of_each_bin();
        let lone_bin_of_band = layout
            .center_bin_of_each_band()
            .into_iter()
            .enumerate()
            .map(|(band, bin)| (!band_of_bin.contains(&Some(band))).then_some(bin))
            .collect();
        Ok(Self {
            config: *config,
            fft: RadixTwoFft::new(size),
            amplitude_scale: 2.0 / window_sum,
            window,
            history: std::iter::repeat_n(0.0, size).collect(),
            samples_since_frame: 0,
            band_of_bin,
            lone_bin_of_band,
            band_energy: vec![0.0; layout.bands],
            scratch_re: vec![0.0; size],
            scratch_im: vec![0.0; size],
        })
    }

    /// Takes mono samples from -1 to 1 and returns one frame for every hop they complete.
    pub(crate) fn push_samples(&mut self, samples: &[f32]) -> Vec<BandMagnitudes> {
        let hop = self.config.hop_size as usize;
        let mut frames = Vec::with_capacity((self.samples_since_frame + samples.len()) / hop);
        for &sample in samples {
            self.history.pop_front();
            self.history.push_back(sample);
            self.samples_since_frame += 1;
            if self.samples_since_frame == hop {
                self.samples_since_frame = 0;
                frames.push(self.analyse_window());
            }
        }
        frames
    }

    fn analyse_window(&mut self) -> BandMagnitudes {
        for (index, (sample, weight)) in self.history.iter().zip(&self.window).enumerate() {
            self.scratch_re[index] = sample * weight;
            self.scratch_im[index] = 0.0;
        }
        self.fft.forward(&mut self.scratch_re, &mut self.scratch_im);

        self.band_energy.fill(0.0);
        for (bin, band) in self.band_of_bin.iter().enumerate() {
            if let Some(band) = *band {
                self.band_energy[band] += self.bin_energy(bin);
            }
        }
        for (band, bin) in self.lone_bin_of_band.iter().enumerate() {
            if let Some(bin) = *bin {
                self.band_energy[band] = self.bin_energy(bin);
            }
        }
        self.band_energy
            .iter()
            .map(|energy| magnitude_from_amplitude(energy.sqrt(), &self.config))
            .collect()
    }

    /// The energy of one FFT bin.
    fn bin_energy(&self, bin: usize) -> f32 {
        let re = self.scratch_re[bin];
        let im = self.scratch_im[bin];
        let amplitude = (re * re + im * im).sqrt() * self.amplitude_scale;
        amplitude * amplitude
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_matches_direct_dft() {
        let fft = RadixTwoFft::new(16);
        let input: Vec<f32> = (0..16).map(|n| ((n * 7) % 5) as f32 - 2.0).collect();
        let mut re = input.clone();
        let mut im = vec![0.0; 16];
        fft.forward(&mut re, &mut im);
        for k in 0..16 {
            let (mut exp_re, mut exp_im) = (0.0f64, 0.0f64);
            for (n, x) in input.iter().enumerate() {
                let angle = -2.0 * PI * (k * n) as f64 / 16.0;
                exp_re += *x as f64 * angle.cos();
                exp_im += *x as f64 * angle.sin();
            }
            assert!((re[k] as f64 - exp_re).abs() < 1e-3, "re[{k}]");
            assert!((im[k] as f64 - exp_im).abs() < 1e-3, "im[{k}]");
        }
    }
}
