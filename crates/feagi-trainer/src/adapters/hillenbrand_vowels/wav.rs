//! 16-bit mono PCM WAV reader for Hillenbrand token files.
//!
//! The published recordings are 16 kHz, 16-bit, mono PCM. This reader takes the rate and
//! the sample count from the file. It does not convert other layouts.

/// Mono PCM samples in `[-1, 1]` and the rate stored in the WAV header.
#[derive(Debug, Clone, PartialEq)]
pub struct PcmWav {
    /// Sample rate in hertz, from the `fmt` chunk.
    pub sample_rate_hz: u32,
    /// Samples in `[-1, 1]`.
    pub samples: Vec<f32>,
}

/// Reads a 16-bit mono PCM WAV. Returns the reason the bytes are not that layout.
pub fn read_pcm16_mono(bytes: &[u8]) -> Result<PcmWav, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF WAVE file".to_string());
    }
    let mut offset = 12usize;
    let mut audio_format = None;
    let mut channels = None;
    let mut sample_rate_hz = None;
    let mut bits_per_sample = None;
    let mut data: Option<&[u8]> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let start = offset + 8;
        let end = start
            .checked_add(size)
            .ok_or_else(|| "wav chunk size overflows".to_string())?;
        if end > bytes.len() {
            return Err("wav chunk extends past the file".to_string());
        }
        if id == b"fmt " {
            if size < 16 {
                return Err("wav fmt chunk is shorter than 16 bytes".to_string());
            }
            let chunk = &bytes[start..end];
            audio_format = Some(u16::from_le_bytes([chunk[0], chunk[1]]));
            channels = Some(u16::from_le_bytes([chunk[2], chunk[3]]));
            sample_rate_hz = Some(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            bits_per_sample = Some(u16::from_le_bytes([chunk[14], chunk[15]]));
        } else if id == b"data" {
            data = Some(&bytes[start..end]);
        }
        let padded = size + (size % 2);
        offset = start
            .checked_add(padded)
            .ok_or_else(|| "wav chunk padding overflows".to_string())?;
    }
    let audio_format = audio_format.ok_or_else(|| "wav has no fmt chunk".to_string())?;
    let channels = channels.ok_or_else(|| "wav has no fmt chunk".to_string())?;
    let sample_rate_hz = sample_rate_hz.ok_or_else(|| "wav has no fmt chunk".to_string())?;
    let bits_per_sample = bits_per_sample.ok_or_else(|| "wav has no fmt chunk".to_string())?;
    let data = data.ok_or_else(|| "wav has no data chunk".to_string())?;
    if audio_format != 1 {
        return Err(format!(
            "wav audio format {audio_format} is not uncompressed PCM (1)"
        ));
    }
    if channels != 1 {
        return Err(format!("wav has {channels} channels; expected mono"));
    }
    if bits_per_sample != 16 {
        return Err(format!("wav is {bits_per_sample}-bit; expected 16-bit PCM"));
    }
    if sample_rate_hz == 0 {
        return Err("wav sample rate is 0".to_string());
    }
    if data.len() % 2 != 0 {
        return Err("wav data length is not a whole number of 16-bit samples".to_string());
    }
    let (frames, _) = data.as_chunks::<2>();
    let mut samples = Vec::with_capacity(frames.len());
    for frame in frames {
        let value = i16::from_le_bytes(*frame);
        samples.push(value as f32 / 32768.0);
    }
    Ok(PcmWav {
        sample_rate_hz,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
        let mut data = Vec::new();
        for sample in samples {
            data.extend_from_slice(&sample.to_le_bytes());
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend(data);
        bytes
    }

    #[test]
    fn reads_rate_and_scales_the_full_scale_sample() {
        let decoded = read_pcm16_mono(&wav(16_000, &[0, 16_384, -32768])).expect("wav");
        assert_eq!(decoded.sample_rate_hz, 16_000);
        assert_eq!(decoded.samples.len(), 3);
        assert_eq!(decoded.samples[0], 0.0);
        assert!((decoded.samples[1] - 0.5).abs() < 1e-6);
        assert_eq!(decoded.samples[2], -1.0);
    }

    #[test]
    fn rejects_stereo() {
        let mut bytes = wav(16_000, &[0]);
        bytes[22] = 2;
        let error = read_pcm16_mono(&bytes).unwrap_err();
        assert!(error.contains("mono"), "{error}");
    }
}
