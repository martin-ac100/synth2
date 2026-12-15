//! synth2-server — the synth2 backend.
//!
//! Owns the engine, MIDI input and the PipeWire/ALSA audio stream, and
//! serves the DX7-style HTML GUI plus a JSON API on 127.0.0.1, so the Rust
//! TUI (synth2-tui) and the web GUI can both drive the synth.
//!
//! Usage:
//!   synth2-server                     live mode: engine + MIDI + audio + GUI
//!   synth2-server --preset N          start patch (bank index 0..=127)
//!   synth2-server --patch FILE.json   start patch from a JSON file
//!   synth2-server --bank DIR          instrument bank directory (default
//!                                     instruments/; falls back to the
//!                                     embedded factory bank when empty)
//!   synth2-server --host 127.0.0.1 --port 7777   (defaults as shown)
//!   synth2-server --buffer N          output buffer in frames (default 512;
//!                                     lower = less latency, 0 = auto)
//!
//! Offline CLI modes:
//!   synth2-server --render OUT.wav  [--seconds N] [--preset N] [--patch FILE.json]
//!   synth2-server --render-note NOTE [--velocity V] [--seconds N]
//!                 [--note-off T] [--patch FILE.json] [--outfile FILE.wav]
//!   synth2-server --export-presets [OUT.json]
//!   synth2-server --export-bank [DIR]  write the factory bank as one JSON
//!                 file per instrument (default instruments/)


use std::path::Path;

use synth2::dx7::bank;
use synth2::dx7::patch::{Patch, PRESETS};
use synth2::engine::Engine;
use synth2::server::{build_router, start};
use synth2::wav;

const SAMPLE_RATE: f32 = 44100.0;
const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 7777;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // ── Offline CLI modes ────────────────────────────────────────────
    if let Some(pos) = args.iter().position(|a| a == "--export-presets") {
        let out = args.get(pos + 1).cloned().unwrap_or_else(|| "presets.json".into());
        match serde_json::to_string_pretty(&PRESETS.as_slice()) {
            Ok(j) => {
                if let Err(e) = std::fs::write(&out, j) {
                    eprintln!("synth2-server: cannot write {out}: {e}");
                    std::process::exit(1);
                }
                println!("exported {} presets -> {}", PRESETS.len(), out);
            }
            Err(e) => eprintln!("synth2-server: preset serialization failed: {e}"),
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--export-bank") {
        let dir = args
            .get(pos + 1)
            .cloned()
            .filter(|a| !a.starts_with("--"))
            .unwrap_or_else(|| "instruments".into());
        match bank::write_bank(Path::new(&dir), &bank::factory_bank()) {
            Ok(n) => println!("exported {n} instruments -> {dir}/"),
            Err(e) => {
                eprintln!("synth2-server: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--render-note") {
        let note: u8 = args.get(pos + 1).and_then(|v| v.parse().ok()).unwrap_or(60);
        let velocity: u8 = flag_f32(&args, "--velocity").map(|v| v as u8).unwrap_or(100);
        let seconds = flag_f32(&args, "--seconds").unwrap_or(2.5);
        let note_off = flag_f32(&args, "--note-off").unwrap_or(1.0).min(seconds);
        let (bank, _) = load_bank(&args);
        let patch = start_patch(&args, &bank);
        let out = flag(&args, "--outfile").unwrap_or_else(|| format!("note{note}.wav"));
        offline_render_note(&out, note, velocity, seconds, note_off, patch);
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--render") {
        let out = args.get(pos + 1).cloned().unwrap_or_else(|| "out.wav".into());
        let seconds = flag_f32(&args, "--seconds").unwrap_or(4.0);
        let (bank, _) = load_bank(&args);
        let patch = start_patch(&args, &bank);
        offline_render(&out, seconds, patch);
        return;
    }

    // ── Live server mode ──────────────────────────────────────────────
    live(&args);
}

/// Parse `--flag value` from the argument list.
fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn flag_f32(args: &[String], name: &str) -> Option<f32> {
    flag(args, name).and_then(|v| v.parse().ok())
}

/// Load the instrument bank: JSON files from `--bank DIR` (default
/// `instruments/`), falling back to the embedded factory bank when the
/// directory is missing or empty. Returns the bank plus a short label of
/// where it came from (for the startup log).
fn load_bank(args: &[String]) -> (Vec<Patch>, String) {
    let dir = flag(args, "--bank").unwrap_or_else(|| "instruments".into());
    let bank = bank::load_bank(Path::new(&dir));
    if bank.is_empty() {
        (bank::factory_bank(), "embedded factory bank".into())
    } else {
        (bank, format!("{dir}/"))
    }
}

/// Resolve the starting patch from `--preset` / `--patch` flags. `--preset N`
/// indexes the active bank (0..=127).
fn start_patch(args: &[String], bank: &[Patch]) -> Patch {
    if let Some(file) = flag(args, "--patch") {
        match std::fs::read_to_string(&file) {
            Ok(json) => match serde_json::from_str::<Patch>(&json) {
                Ok(mut p) => {
                    p.sanitize();
                    return p;
                }
                Err(e) => eprintln!("synth2-server: bad patch file {file}: {e}"),
            },
            Err(e) => eprintln!("synth2-server: cannot read {file}: {e}"),
        }
    }
    if let Some(n) = flag(args, "--preset").and_then(|v| v.parse::<usize>().ok()) {
        if let Some(p) = bank.get(n) {
            return p.clone();
        }
        eprintln!("synth2-server: preset {n} out of range (0..={})", bank.len() - 1);
    }
    bank[0].clone()
}

// ────────────────────────────────────────────────────────── offline ---

/// Render a scripted chord progression offline and write a 16-bit WAV.
fn offline_render(path: &str, seconds: f32, patch: Patch) {
    let mut engine = Engine::new(patch);
    // C — Am — F — G, one second each.
    let chords: [[u8; 4]; 4] = [
        [60, 64, 67, 72],
        [57, 60, 64, 69],
        [53, 57, 60, 65],
        [55, 59, 62, 67],
    ];
    let total_frames = (seconds.max(0.1) * SAMPLE_RATE) as usize;
    let mut samples = vec![0.0f32; total_frames * 2];
    let block = 4410usize; // 0.1 s
    let mut pos = 0usize;
    let mut current = usize::MAX;
    let mut held: Vec<u8> = Vec::new();

    while pos < total_frames {
        let chord = ((pos as f32 / SAMPLE_RATE) as usize).min(chords.len() - 1);
        if chord != current {
            for n in &held {
                engine.note_off(*n);
            }
            held = chords[chord].to_vec();
            for n in &held {
                engine.note_on(*n, 100);
            }
            current = chord;
        }
        let n = block.min(total_frames - pos);
        let mut buf = vec![0.0f32; n * 2];
        engine.render(&mut buf, SAMPLE_RATE);
        // `pos` counts frames; the buffer is interleaved stereo, so each
        // frame occupies two samples.
        samples[2 * pos..2 * pos + n * 2].copy_from_slice(&buf);
        pos += n;
    }

    let stats = wav::Stats::compute(&samples);
    if let Err(e) = wav::write_wav(path, &samples, SAMPLE_RATE as u32) {
        eprintln!("synth2-server: cannot write {path}: {e}");
        std::process::exit(1);
    }
    println!(
        "rendered {:.1}s -> {} | peak {:.3} rms {:.3} clipped {} samples",
        seconds, path, stats.peak, stats.rms, stats.clipped
    );
}

/// Render a single note to a WAV file (offline).
fn offline_render_note(path: &str, note: u8, velocity: u8, seconds: f32, note_off: f32, patch: Patch) {
    let mut engine = Engine::new(patch);
    engine.note_on(note, velocity);
    let frames = (seconds.max(0.1) * SAMPLE_RATE) as usize;
    let off_frame = (note_off * SAMPLE_RATE) as usize;
    let mut samples = vec![0.0f32; frames * 2];
    let block = 4410usize;
    let mut pos = 0usize;
    // Render up to the note-off frame, then release, then render the tail.
    while pos < off_frame.min(frames) {
        let n = block.min(off_frame - pos).min(frames - pos);
        let mut buf = vec![0.0f32; n * 2];
        engine.render(&mut buf, SAMPLE_RATE);
        samples[2 * pos..2 * pos + n * 2].copy_from_slice(&buf);
        pos += n;
    }
    if pos < frames {
        engine.note_off(note);
        while pos < frames {
            let n = block.min(frames - pos);
            let mut buf = vec![0.0f32; n * 2];
            engine.render(&mut buf, SAMPLE_RATE);
            samples[2 * pos..2 * pos + n * 2].copy_from_slice(&buf);
            pos += n;
        }
    }
    let stats = wav::Stats::compute(&samples);
    if let Err(e) = wav::write_wav(path, &samples, SAMPLE_RATE as u32) {
        eprintln!("synth2-server: cannot write {path}: {e}");
        std::process::exit(1);
    }
    println!(
        "rendered note {note} {:.2}s -> {} | peak {:.3} rms {:.3} clipped {} samples",
        seconds, path, stats.peak, stats.rms, stats.clipped
    );
}

// ──────────────────────────────────────────────────────────── live ---

/// Run the live synth server: engine + MIDI in + audio out + HTTP API + GUI.
fn live(args: &[String]) {
    let (bank, bank_src) = load_bank(args);
    println!("synth2-server: bank: {} instruments ({})", bank.len(), bank_src);
    let patch = start_patch(args, &bank);
    let host = flag(args, "--host").unwrap_or_else(|| DEFAULT_HOST.into());
    let port = flag(args, "--port")
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);
    let buffer = flag(args, "--buffer")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0); // 0 = default (BUFFER_FRAMES)

    let (running, _failed) = start(patch, buffer, bank);

    let state = running.state.clone();
    let router = build_router(state);

    let addr = format!("{host}:{port}");
    println!("synth2-server: http://{addr}");
    println!("synth2-server: GUI: http://{addr}/  (TUI: synth2-tui)");

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let result = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| format!("cannot bind {addr}: {e}"))?;
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
                println!("\nsynth2-server: shutting down");
            })
            .await
            .map_err(|e| format!("serve: {e}"))
    });

    // Keep engine, audio and MIDI alive for the whole serve; dropping the
    // running handle stops audio/MIDI cleanly when the server exits.
    drop(running);

    if let Err(e) = result {
        eprintln!("synth2-server: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_patch_defaults_to_first_bank_instrument() {
        let args: Vec<String> = vec!["synth2-server".into()];
        let bank = bank::factory_bank();
        assert_eq!(start_patch(&args, &bank).name, bank[0].name);
    }

    #[test]
    fn start_patch_preset_flag_indexes_the_bank() {
        let args: Vec<String> = vec!["synth2-server".into(), "--preset".into(), "2".into()];
        let bank = bank::factory_bank();
        assert_eq!(start_patch(&args, &bank).name, bank[2].name);
    }

    #[test]
    fn load_bank_falls_back_to_factory_when_dir_missing() {
        let args: Vec<String> = vec![
            "synth2-server".into(),
            "--bank".into(),
            "/nonexistent/synth2-bank".into(),
        ];
        let (bank, src) = load_bank(&args);
        assert_eq!(bank.len(), 128);
        assert_eq!(src, "embedded factory bank");
    }

    #[test]
    fn offline_render_produces_audible_wav() {
        let path = std::env::temp_dir().join("synth2_server_test.wav");
        let path_str = path.to_str().unwrap();
        offline_render(path_str, 2.0, PRESETS[0].clone());
        let bytes = std::fs::read(path_str).unwrap();
        assert!(bytes.len() > 44 + 1000);
        assert_eq!(&bytes[0..4], b"RIFF");
        // Audibility: scan a window around the middle (a single sample can
        // land on a waveform zero-crossing even in a loud render).
        let start = 44 + bytes.len() / 2 - 4096;
        let mut peak = 0i16;
        for chunk in bytes[start..start + 8192].chunks_exact(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]);
            peak = peak.max(s.abs());
        }
        assert!(peak > 100, "expected audible content, got peak {peak}");
        // Regression guard: the tail must be audible too.
        let tail = 44 + (bytes.len() - 44) - 8192;
        let mut tail_peak = 0i16;
        for chunk in bytes[tail..].chunks_exact(2) {
            let s = i16::from_le_bytes([chunk[0], chunk[1]]);
            tail_peak = tail_peak.max(s.abs());
        }
        assert!(tail_peak > 100, "expected audible tail, got peak {tail_peak}");
        std::fs::remove_file(path_str).ok();
    }
}
