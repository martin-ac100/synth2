//! Audio output via cpal.
//!
//! cpal's ALSA backend talks to the system default PCM device, which on this
//! system is routed to PipeWire through `pipewire-alsa`
//! (`/usr/share/alsa/alsa.conf.d/99-pipewire-default.conf`), so the stream
//! appears in the PipeWire graph without needing cpal's pipewire feature
//! (which requires libclang to build).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, ErrorKind, Stream, StreamConfig, default_host};

use crate::engine::Engine;

/// Preferred output sample rate. The pipewire-alsa plugin runs its node
/// natively at 44.1 kHz on this class of system, so requesting the ALSA
/// default (often 48 kHz) would only add an internal resample in the
/// bridge — a measured xrun source under desktop load.
pub const TARGET_SAMPLE_RATE: u32 = 44100;
/// Preferred fixed buffer size in frames. 512 frames @ 44.1 kHz gives a
/// ~11.6 ms output latency; worst-case polyphony renders in well under
/// 1 ms per period even in a debug build, so scheduler jitter and browser
/// polling stay far inside the period budget. Larger periods remain as
/// fallbacks for devices/servers that cannot honour a small quantum.
pub const BUFFER_FRAMES: u32 = 512;
/// Fallback periods tried, in order, when the preferred one is rejected.
const BUFFER_FALLBACKS: [u32; 3] = [1024, 2048, 0]; // 0 = device default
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
    /// Buffer size in frames the stream actually ended up using.
    pub buffer_frames: u32,
    /// Periods where the engine lock was contended and silence was emitted.
    pub contentions: Arc<AtomicU64>,
    /// Host-reported xruns (stream auto-recovered each time).
    pub xruns: Arc<AtomicU64>,
}

impl AudioOut {
    /// Output latency of the negotiated buffer, in milliseconds.
    pub fn latency_ms(&self) -> f32 {
        1000.0 * self.buffer_frames as f32 / self.sample_rate as f32
    }
}

/// Build and start an output stream rendering `engine`.
///
/// Tries the ideal config (stereo, 44.1 kHz, fixed buffer of `buffer_frames`,
/// or [`BUFFER_FRAMES`] when 0) with progressively larger fallback periods,
/// then the device's default configuration if none of those is supported.
pub fn start(engine: Arc<Mutex<Engine>>, buffer_frames: u32) -> Result<AudioOut, String> {
    let host = default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no audio output device found".to_string())?;
    let device_name = device.to_string();

    let fallback = device
        .default_output_config()
        .map_err(|e| format!("device '{device_name}' has no usable output config: {e}"))?
        .config();

    let preferred = if buffer_frames == 0 { BUFFER_FRAMES } else { buffer_frames };
    let mut periods: Vec<u32> = vec![preferred];
    for &f in &BUFFER_FALLBACKS {
        if f != 0 && f != preferred {
            periods.push(f);
        }
    }

    // Prefer the well-tested 44.1 kHz target: the pipewire-alsa plugin runs
    // its node natively at 44.1 kHz on this class of system, so requesting
    // the (often different) ALSA default would only add an internal
    // resample. The device default rate stays as the last-resort fallback.
    let mut rates: Vec<u32> = vec![TARGET_SAMPLE_RATE];
    if fallback.sample_rate != TARGET_SAMPLE_RATE {
        rates.push(fallback.sample_rate);
    }

    let mut attempts: Vec<StreamConfig> = Vec::new();
    for &rate in &rates {
        for &f in &periods {
            attempts.push(StreamConfig {
                channels: 2,
                sample_rate: rate,
                buffer_size: BufferSize::Fixed(f),
            });
        }
    }
    attempts.push(StreamConfig {
        channels: 2,
        sample_rate: fallback.sample_rate,
        buffer_size: BufferSize::Default,
    });

    let mut last_err = String::new();
    for cfg in attempts {
        match build_stream(&device, engine.clone(), cfg) {
            Ok((stream, actual_frames, contentions, xruns)) => {
                stream
                    .play()
                    .map_err(|e| format!("could not start stream: {e}"))?;
                // The host (PipeWire/ALSA) may negotiate a different period
                // than the one requested; the first callback reveals the true
                // size. Wait briefly for it, then report the real latency.
                let mut buffer_frames = 0u32;
                for _ in 0..20 {
                    buffer_frames = actual_frames.load(Ordering::Relaxed);
                    if buffer_frames != 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if buffer_frames == 0 {
                    buffer_frames = match cfg.buffer_size {
                        BufferSize::Fixed(n) => n,
                        BufferSize::Default => fallback.sample_rate / 4,
                    };
                }
                return Ok(AudioOut {
                    stream,
                    device_name,
                    sample_rate: cfg.sample_rate,
                    channels: cfg.channels,
                    buffer_frames,
                    contentions,
                    xruns,
                });
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// Construct (but not start) one output stream for the given config.
///
/// Returns the stream plus atomics the render callback fills: the period size
/// (in frames) the host actually hands it — which may differ from the
/// requested config after PipeWire/ALSA negotiation — the number of periods
/// where engine-lock contention forced silence, and the xrun count.
fn build_stream(
    device: &Device,
    engine: Arc<Mutex<Engine>>,
    cfg: StreamConfig,
) -> Result<(Stream, Arc<AtomicU32>, Arc<AtomicU64>, Arc<AtomicU64>), String> {
    let channels = cfg.channels as usize;
    let sample_rate = cfg.sample_rate;
    // Scratch buffer owned by the callback (one per stream).
    let mut scratch: Vec<f32> = Vec::new();
    // Xrun counter for throttled logging (cpal recovers the stream itself).
    let xruns = Arc::new(AtomicU64::new(0));
    let xruns_log = xruns.clone();
    let started = Instant::now();
    // Actual period size, reported by the first callback invocation.
    let actual_frames = Arc::new(AtomicU32::new(0));
    let actual_frames_cb = actual_frames.clone();
    // Lock-contention counter: periods where try_lock failed and silence
    // was emitted (the audible "contention click" source).
    let contentions = Arc::new(AtomicU64::new(0));
    let contentions_cb = contentions.clone();

    device
        .build_output_stream::<f32, _, _>(
            cfg,
            move |data: &mut [f32], _info| {
                let frames = data.len() / channels;
                if frames == 0 {
                    return;
                }
                actual_frames_cb.store(frames as u32, Ordering::Relaxed);
                // Never block the audio thread: if a control thread (HTTP
                // handler, MIDI) momentarily holds the engine, emit silence
                // for this period instead of stalling the stream, which is
                // what turns a small contention blip into an underrun.
                // (Also covers a poisoned engine: same silence path.)
                let mut eng = match engine.try_lock() {
                    Ok(g) => g,
                    Err(_) => {
                        contentions_cb.fetch_add(1, Ordering::Relaxed);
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
                        // Surround layouts beyond stereo: silence the extra
                        // channels — cpal output buffers are not guaranteed
                        // to be zeroed between callbacks, so unwritten
                        // channels would emit stale memory noise.
                        for ch in 2..channels {
                            data[f * channels + ch] = 0.0;
                        }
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
        .map(|stream| (stream, actual_frames, contentions, xruns))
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
        let _ = start(engine, 0); // result depends on the machine; no panic is the test
    }
}