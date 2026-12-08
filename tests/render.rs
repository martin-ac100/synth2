//! End-to-end render test: engine -> WAV with real audible content.

use synth2::dx7::patch::{OperatorPatch, Patch};
use synth2::engine::Engine;
use synth2::wav;

fn loud_patch() -> Patch {
    let mut p = Patch::default();
    p.algorithm = 15; // UI 16: single-carrier FM tower
    p.feedback = 3;
    p.volume = 85;
    p.operators[0] = OperatorPatch {
        freq_coarse: 1,
        freq_fine: 0,
        detune: 0,
        waveform: 1,
        rate1: 90,
        rate2: 50,
        rate3: 50,
        rate4: 50,
        level1: 87,
        level2: 69,
        level3: 49,
        level4: 0,
        velocity: 0,
        ams: 0,
    };
    p
}

#[test]
fn renders_audible_non_clipping_audio() {
    let mut e = Engine::new(loud_patch());
    let sr = 44100.0;
    let mut samples = vec![0.0f32; 44100 * 2]; // one second
    e.note_on(48, 110);
    e.render(&mut samples, sr);
    let stats = wav::Stats::compute(&samples);
    assert!(stats.peak > 0.02, "peak too low: {}", stats.peak);
    assert_eq!(stats.clipped, 0, "output should not clip");
    assert!(stats.rms > 0.001, "rms too low: {}", stats.rms);
}

#[test]
fn renders_wav_file() {
    let mut e = Engine::new(loud_patch());
    let sr = 44100.0;
    let mut samples = vec![0.0f32; 22050 * 2];
    e.note_on(60, 100);
    e.render(&mut samples, sr);
    let path = std::env::temp_dir().join("synth2_integration.wav");
    let path_str = path.to_str().unwrap();
    wav::write_wav(path_str, &samples, 44100).unwrap();
    let bytes = std::fs::read(path_str).unwrap();
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(bytes.len(), 44 + samples.len() * 2);
    std::fs::remove_file(path_str).ok();
}

#[test]
fn all_presets_render_without_panic() {
    for preset in synth2::dx7::patch::PRESETS.iter() {
        let mut e = Engine::new(preset.clone());
        // One second: slow-attack presets need time to reach audible level.
        let mut buf = vec![0.0f32; 44100 * 2];
        e.note_on(60, 127);
        e.render(&mut buf, 44100.0);
        let stats = wav::Stats::compute(&buf);
        assert!(stats.peak > 0.001, "preset {} silent", preset.name);
        assert_eq!(stats.clipped, 0, "preset {} clips", preset.name);
    }
}