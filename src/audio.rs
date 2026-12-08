//! Audio output via cpal.
//!
//! cpal's ALSA backend talks to the system default PCM device, which on this
//! system is routed to PipeWire through `pipewire-alsa`
//! (`/usr/share/alsa/alsa.conf.d/99-pipewire-default.conf`), so the stream
//! appears in the PipeWire graph without needing cpal's pipewire feature
//! (which requires libclang to build).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, Stream, StreamConfig, default_host};

use crate::engine::Engine;

/// Preferred output sample rate.
pub const TARGET_SAMPLE_RATE: u32 = 44100;
/// Preferred fixed buffer size in frames (low latency, stable).
pub const BUFFER_FRAMES: u32 = 512;
/// How long stream construction may block before failing.
const CONSTRUCT_TIMEOUT: Duration = Duration::from_millis(500);

/// A running output stream plus the config it ended up using.
pub struct AudioOut {
    pub stream: Stream,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Build and start an output stream rendering `engine`.
///
/// Tries the ideal config (stereo, 44.1 kHz, fixed 512-frame buffer) and
/// falls back to the device's default configuration if that is unsupported.
pub fn start(engine: Arc<Mutex<Engine>>) -> Result<AudioOut, String> {
    let host = default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no audio output device found".to_string())?;
    let device_name = device.to_string();

    let fallback = device
        .default_output_config()
        .map_err(|e| format!("device '{device_name}' has no usable output config: {e}"))?
        .config();

    let attempts = [
        StreamConfig {
            channels: 2,
            sample_rate: TARGET_SAMPLE_RATE,
            buffer_size: BufferSize::Fixed(BUFFER_FRAMES),
        },
        StreamConfig {
            channels: 2,
            sample_rate: fallback.sample_rate,
            buffer_size: BufferSize::Default,
        },
    ];

    let mut last_err = String::new();
    for cfg in attempts {
        match build_stream(&device, engine.clone(), cfg) {
            Ok(stream) => {
                stream
                    .play()
                    .map_err(|e| format!("could not start stream: {e}"))?;
                return Ok(AudioOut {
                    stream,
                    device_name,
                    sample_rate: cfg.sample_rate,
                    channels: cfg.channels,
                });
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// Construct (but not start) one output stream for the given config.
fn build_stream(
    device: &Device,
    engine: Arc<Mutex<Engine>>,
    cfg: StreamConfig,
) -> Result<Stream, String> {
    let channels = cfg.channels as usize;
    let sample_rate = cfg.sample_rate;
    // Scratch buffer owned by the callback (one per stream).
    let mut scratch: Vec<f32> = Vec::new();

    device
        .build_output_stream::<f32, _, _>(
            cfg,
            move |data: &mut [f32], _info| {
                let frames = data.len() / channels;
                if frames == 0 {
                    return;
                }
                // Render mono-upmixed stereo into the scratch buffer.
                if scratch.len() < frames * 2 {
                    scratch.resize(frames * 2, 0.0);
                }
                let mut eng = match engine.lock() {
                    Ok(g) => g,
                    Err(_) => {
                        // Poisoned engine: emit silence rather than panic.
                        for s in data.iter_mut() {
                            *s = 0.0;
                        }
                        return;
                    }
                };
                eng.render(&mut scratch[..frames * 2], sample_rate as f32);
                // Mono average -> all output channels.
                for f in 0..frames {
                    let m = 0.5 * (scratch[f * 2] + scratch[f * 2 + 1]);
                    for c in 0..channels {
                        data[f * channels + c] = m;
                    }
                }
            },
            move |e| eprintln!("synth2: audio stream error: {e}"),
            Some(CONSTRUCT_TIMEOUT),
        )
        .map_err(|e| format!("could not open stream: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dx7::patch::Patch;

    #[test]
    fn start_reports_error_without_device() {
        // In a headless test environment there may be no output device; the
        // function must return Err cleanly rather than panic either way.
        let engine = Arc::new(Mutex::new(Engine::new(Patch::default())));
        let _ = start(engine); // result depends on the machine; no panic is the test
    }
}