//! 16-bit PCM stereo WAV writing and audio statistics.
//!
//! Used by the offline `--render` mode and by the test suite to verify that
//! the engine produces real (non-silent, non-clipping) audio.

use std::fs::File;
use std::io::{BufWriter, Write};

/// Audio statistics for a block of interleaved stereo samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// Maximum absolute sample value (before clipping).
    pub peak: f32,
    /// Root-mean-square level.
    pub rms: f32,
    /// Number of samples that exceeded ±1.0.
    pub clipped: usize,
    /// Number of samples (frames x channels).
    pub samples: usize,
}

impl Stats {
    /// Compute peak/RMS/clip statistics for interleaved samples.
    pub fn compute(samples: &[f32]) -> Self {
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f64;
        let mut clipped = 0usize;
        for &s in samples {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            if a > 1.0 {
                clipped += 1;
            }
            sum_sq += (s as f64) * (s as f64);
        }
        let rms = if samples.is_empty() {
            0.0
        } else {
            ((sum_sq / samples.len() as f64) as f32).sqrt()
        };
        Self { peak, rms, clipped, samples: samples.len() }
    }
}

/// Write interleaved stereo f32 samples as a 16-bit PCM WAV file.
/// Samples are hard-clipped to ±1.0.
pub fn write_wav(path: &str, samples: &[f32], sample_rate: u32) -> std::io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);

    let channels: u16 = 2;
    let bits: u16 = 16;
    let byte_rate = sample_rate * channels as u32 * (bits as u32 / 8);
    let block_align = channels * (bits / 8);
    let data_size = (samples.len() * 2) as u32; // f32 -> i16 = 2 bytes each

    // RIFF header.
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_size).to_le_bytes())?;
    file.write_all(b"WAVE")?;
    // fmt chunk.
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?; // PCM: chunk size 16
    file.write_all(&1u16.to_le_bytes())?; // audio format: PCM
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&bits.to_le_bytes())?;
    // data chunk.
    file.write_all(b"data")?;
    file.write_all(&data_size.to_le_bytes())?;
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        file.write_all(&v.to_le_bytes())?;
    }
    file.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_basics() {
        let s = Stats::compute(&[0.0, 0.5, -0.5, 1.5, -1.5]);
        assert!((s.peak - 1.5).abs() < 1e-6);
        assert_eq!(s.clipped, 2);
        assert!(s.rms > 0.0 && s.rms < 1.5);
    }

    #[test]
    fn stats_empty() {
        let s = Stats::compute(&[]);
        assert_eq!(s.peak, 0.0);
        assert_eq!(s.rms, 0.0);
    }

    #[test]
    fn wav_roundtrip_header() {
        let path = std::env::temp_dir().join("synth2_test.wav");
        let path = path.to_str().unwrap();
        let samples: Vec<f32> = (0..1000).map(|i| (i as f32 / 500.0 - 1.0) * 0.5).collect();
        write_wav(path, &samples, 44100).unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(&bytes[36..40], b"data");
        // 44-byte header + 2 bytes per sample.
        assert_eq!(bytes.len(), 44 + samples.len() * 2);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn wav_clips_extremes() {
        let path = std::env::temp_dir().join("synth2_clip.wav");
        let path = path.to_str().unwrap();
        write_wav(path, &[2.0, -2.0, 0.0], 48000).unwrap();
        let bytes = std::fs::read(path).unwrap();
        // First sample after the 44-byte header: +32767, then -32767.
        let s0 = i16::from_le_bytes([bytes[44], bytes[45]]);
        let s1 = i16::from_le_bytes([bytes[46], bytes[47]]);
        assert_eq!(s0, i16::MAX);
        assert_eq!(s1, -i16::MAX);
        std::fs::remove_file(path).ok();
    }
}