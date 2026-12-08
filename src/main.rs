//! synth2 — a DX7-style FM software synthesizer.
//!
//! MIDI-in from any ALSA/PipeWire MIDI source (hardware ports, or a virtual
//! port when none exist), authentic 32-algorithm DX7 routing with six
//! operators per voice, a ratatui TUI for live parameter editing, and audio
//! output through PipeWire (via the ALSA default device).
//!
//! Usage:
//!   synth2                     live mode: TUI + MIDI in + audio out
//!   synth2 --render OUT.wav    offline: render a scripted chord demo to WAV
//!       [--seconds N]          demo length (default 4)
//!       [--preset N]           start patch (preset index 0..=6)
//!       [--patch FILE.json]    start patch from a JSON file

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossterm::event::{self, Event};
use synth2::dx7::patch::{Patch, PRESETS};
use synth2::engine::Engine;
use synth2::midi::MidiStatus;
use synth2::{audio, midi, tui, wav};

const SAMPLE_RATE: f32 = 44100.0;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if let Some(pos) = args.iter().position(|a| a == "--export-presets") {
        let out = args.get(pos + 1).cloned().unwrap_or_else(|| "presets.json".into());
        match serde_json::to_string_pretty(&PRESETS.as_slice()) {
            Ok(j) => {
                if let Err(e) = std::fs::write(&out, j) {
                    eprintln!("synth2: cannot write {out}: {e}");
                    std::process::exit(1);
                }
                println!("exported {} presets -> {}", PRESETS.len(), out);
            }
            Err(e) => eprintln!("synth2: preset serialization failed: {e}"),
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--render-note") {
        // Hidden single-note offline render: used for verification and
        // differential testing against the reference oracle.
        let note: u8 = args.get(pos + 1).and_then(|v| v.parse().ok()).unwrap_or(60);
        let velocity: u8 = flag_f32(&args, "--velocity").map(|v| v as u8).unwrap_or(100);
        let seconds = flag_f32(&args, "--seconds").unwrap_or(2.5);
        let note_off = flag_f32(&args, "--note-off").unwrap_or(1.0).min(seconds);
        let patch = start_patch(&args);
        let out = flag(&args, "--outfile").unwrap_or_else(|| format!("note{note}.wav"));
        offline_render_note(&out, note, velocity, seconds, note_off, patch);
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--render") {
        let out = args.get(pos + 1).cloned().unwrap_or_else(|| "out.wav".into());
        let seconds = flag_f32(&args, "--seconds").unwrap_or(4.0);
        let patch = start_patch(&args);
        offline_render(&out, seconds, patch);
        return;
    }

    if let Err(e) = live(&args) {
        eprintln!("synth2: {e}");
        std::process::exit(1);
    }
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

/// Resolve the starting patch from `--preset` / `--patch` flags.
fn start_patch(args: &[String]) -> Patch {
    if let Some(file) = flag(args, "--patch") {
        match std::fs::read_to_string(&file) {
            Ok(json) => match serde_json::from_str::<Patch>(&json) {
                Ok(mut p) => {
                    p.sanitize();
                    return p;
                }
                Err(e) => eprintln!("synth2: bad patch file {file}: {e}"),
            },
            Err(e) => eprintln!("synth2: cannot read {file}: {e}"),
        }
    }
    if let Some(n) = flag(args, "--preset").and_then(|v| v.parse::<usize>().ok()) {
        if let Some(p) = PRESETS.get(n) {
            return p.clone();
        }
        eprintln!("synth2: preset {n} out of range (0..={})", PRESETS.len() - 1);
    }
    PRESETS[0].clone()
}

// ---------------------------------------------------------- offline mode ---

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
        eprintln!("synth2: cannot write {path}: {e}");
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
        eprintln!("synth2: cannot write {path}: {e}");
        std::process::exit(1);
    }
    println!(
        "rendered note {note} {:.2}s -> {} | peak {:.3} rms {:.3} clipped {} samples",
        seconds, path, stats.peak, stats.rms, stats.clipped
    );
}
// ------------------------------------------------------------- live mode ---

/// Run the live synthesizer: audio out, MIDI in, TUI.
fn live(args: &[String]) -> Result<(), String> {
    let patch = start_patch(args);
    let engine = Arc::new(Mutex::new(Engine::new(patch)));
    let midi_status = Arc::new(Mutex::new(MidiStatus::default()));

    // Audio output (ALSA default device -> PipeWire via pipewire-alsa).
    let audio = match audio::start(engine.clone()) {
        Ok(a) => {
            println!(
                "synth2: audio: {} @ {} Hz",
                a.device_name, a.sample_rate
            );
            Some(a)
        }
        Err(e) => {
            eprintln!("synth2: audio unavailable ({e}) — running silent");
            None
        }
    };
    let device = audio
        .as_ref()
        .map(|a| format!("{} @ {}Hz", a.device_name, a.sample_rate))
        .unwrap_or_else(|| "no audio".into());

    // MIDI input: every hardware port; if none exist, expose a virtual port
    // so other applications can play the synth.
    let (mut conns, failed) = midi::connect_hardware(engine.clone(), midi_status.clone());
    for f in &failed {
        eprintln!("synth2: midi: {f}");
    }
    if conns.is_empty() {
        #[cfg(unix)]
        match midi::create_virtual_port(engine.clone(), midi_status.clone(), "synth2") {
            Ok(c) => {
                conns.push(c);
                println!("synth2: no MIDI inputs found — created virtual port 'synth2' (play it from any application)");
            }
            Err(e) => eprintln!("synth2: virtual MIDI port failed: {e}"),
        }
        #[cfg(not(unix))]
        println!("synth2: no MIDI input ports found");
    } else {
        println!("synth2: midi: {} input port(s)", conns.len());
    }

    // TUI.
    let mut app = tui::App::new(engine.clone(), midi_status.clone());
    app.device = device;
    ratatui::run(|terminal| {
        let mut last_draw = std::time::Instant::now();
        loop {
            if app.quit {
                break;
            }
            let has_event = event::poll(Duration::from_millis(33)).unwrap_or(false);
            if has_event {
                if let Ok(Event::Key(kv)) = event::read() {
                    app.handle_key(kv.code, kv.modifiers);
                }
            }
            app.tick();
            if last_draw.elapsed() >= Duration::from_millis(33) {
                if terminal.draw(|f| tui::ui(&app, f)).is_err() {
                    break;
                }
                last_draw = std::time::Instant::now();
            }
        }
    });

    // Keep streams alive until the TUI exits; dropping them here stops audio
    // and MIDI cleanly.
    drop(audio);
    drop(conns);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_patch_defaults_to_first_preset() {
        let args: Vec<String> = vec!["synth2".into()];
        assert_eq!(start_patch(&args).name, PRESETS[0].name);
    }

    #[test]
    fn start_patch_preset_flag() {
        let args: Vec<String> = vec!["synth2".into(), "--preset".into(), "2".into()];
        assert_eq!(start_patch(&args).name, PRESETS[2].name);
    }

    #[test]
    fn offline_render_produces_audible_wav() {
        let path = std::env::temp_dir().join("synth2_main_test.wav");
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
        // Regression guard: the tail must be audible too. A copy-indexing bug
        // (frames vs interleaved stereo samples) once wrote every block at
        // half the wrong offset, silently zeroing the second half of the file.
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