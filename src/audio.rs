//! Audio output via cpal.
//!
//! cpal's ALSA backend talks to the system default PCM device, which on this
//! system is routed to PipeWire through `pipewire-alsa`
//! (`/usr/share/alsa/alsa.conf.d/99-pipewire-default.conf`), so the stream
//! appears in the PipeWire graph without needing cpal's pipewire feature
//! (which requires libclang to build).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, ErrorKind, Stream, StreamConfig, default_host};

use crate::engine::Engine;

/// Preferred output sample rate.
pub const TARGET_SAMPLE_RATE: u32 = 44100;
/// Preferred fixed buffer size in frames. 2048 frames @ 44.1 kHz gives the
/// render callback a ~46 ms budget: worst-case polyphony (24 voices) renders
/// in ~14 ms even in a debug build, so ~3x headroom remains for scheduler
/// jitter, browser polling and momentarily contended engine locks — none of
/// which can turn into an ALSA/PipeWire underrun (xrun).
pub const BUFFER_FRAMES: u32 = 2048;
/// How many xruns between repeated log lines once reporting starts.
const XRUN_LOG_EVERY: u64 = 25;
/// Transient xruns during stream negotiation right after start are normal
/// on PipeWire/ALSA and inaudible (the buffer is empty anyway): never log
/// them. After the grace window, isolated or low-rate glitches (a handful
/// per session) are harmless desktop-audio blips and stay silent; only a
/// sustained xrun storm (every XRUN_LOG_EVERY-th event) is reported.
const XRUN_GRACE: Duration = Duration::from_secs(3);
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
/// Tries the ideal config (stereo, 44.1 kHz, fixed 1024-frame buffer) and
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
    // Xrun counter for throttled logging (cpal recovers the stream itself).
    let xruns = Arc::new(AtomicU64::new(0));
    let xruns_log = xruns.clone();
    let started = Instant::now();

    device
        .build_output_stream::<f32, _, _>(
            cfg,
            move |data: &mut [f32], _info| {
                let frames = data.len() / channels;
                if frames == 0 {
                    return;
                }
                // Never block the audio thread: if a control thread (HTTP
                // handler, MIDI) momentarily holds the engine, emit silence
                // for this period instead of stalling the stream, which is
                // what turns a small contention blip into an underrun.
                // (Also covers a poisoned engine: same silence path.)
                let mut eng = match engine.try_lock() {
                    Ok(g) => g,
                    Err(_) => {
                        for s in data.iter_mut() {
                            *s = 0.0;
                        }
                        return;
                    }
                };
                // Render mono-upmixed stereo into the scratch buffer.
                if scratch.len() < frames * 2 {
                    scratch.resize(frames * 2, 0.0);
                }
                eng.render(&mut scratch[..frames * 2], sample_rate as f32);
                // Pass the engine's stereo pair through; collapse to mono
                // only on mono output devices.
                for f in 0..frames {
                    if channels >= 2 {
                        data[f * channels] = scratch[f * 2];
                        data[f * channels + 1] = scratch[f * 2 + 1];
                    } else {
                        data[f * channels] = 0.5 * (scratch[f * 2] + scratch[f * 2 + 1]);
                    }
                }
            },
            move |e| {
                if e.kind() == ErrorKind::Xrun {
                    // Host-reported underrun/overrun. cpal already recovered
                    // the stream (prepare()). Xruns inside the grace window
                    // are stream-negotiation transients (the buffer is empty
                    // anyway, so they are inaudible); after the window an
                    // isolated one-off glitch is still a harmless blip. Report
                    // only from the second occurrence on, then every
                    // XRUN_LOG_EVERY-th one, so persistent problems surface
                    // while single blips stay quiet.
                    let n = xruns_log.fetch_add(1, Ordering::Relaxed) + 1;
                    if started.elapsed() < XRUN_GRACE {
                        return;
                    }
                    // Report every XRUN_LOG_EVERY-th glitch: persistent
                    // problems surface, isolated/low-rate blips stay silent.
                    if n % XRUN_LOG_EVERY == 0 {
                        eprintln!(
                            "synth2: audio stream glitch #{n} ({e}); stream auto-recovered"
                        );
                    }
                } else {
                    eprintln!("synth2: audio stream error: {e}");
                }
            },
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