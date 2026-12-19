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
        output_level: 99,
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
        rate_scaling: 0,
        kls_breakpoint: 0,
        kls_left_depth: 0,
        kls_right_depth: 0,
        kls_left_curve: 0,
        kls_right_curve: 0,
        fixed_freq_hz: 0.0,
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

/// A patch with every KRS/KLS field at its neutral 0 default (the state of
/// every pre-KRS/KLS saved patch and of the legacy PRESETS).
fn neutral_krs_kls_patch() -> Patch {
    let mut p = Patch::default();
    p.algorithm = 15; // UI 16: single-carrier FM tower
    p.feedback = 3;
    p.volume = 80;
    p.operators[0] = OperatorPatch {
        freq_coarse: 1,
        freq_fine: 0,
        detune: 0,
        waveform: 1,
        output_level: 99,
        rate1: 90,
        rate2: 50,
        rate3: 50,
        rate4: 50,
        level1: 89,
        level2: 69,
        level3: 49,
        level4: 0,
        velocity: 0,
        ams: 0,
        rate_scaling: 0,
        kls_breakpoint: 0,
        kls_left_depth: 0,
        kls_right_depth: 0,
        kls_left_curve: 0,
        kls_right_curve: 0,
        fixed_freq_hz: 0.0,
    };
    p
}

#[test]
fn neutral_krs_kls_render_is_byte_identical() {
    // Regression golden: a patch with neutral (0) KRS/KLS fields must
    // render bit-stably, so any accidental drift in the neutral render
    // path fails here. Checksums were re-captured after Engine Pass 1 —
    // its intentional changes (feedback shift 9-, oscillator key sync,
    // per-block volume/pitch interpolation, pitch-anchored pan) moved the
    // neutral render; these hashes pin the post-Pass-1 baseline.
    let golden: [(u8, u64); 2] = [
        (60, 0x1ae6bdc8c9c0a634),
        (96, 0xcefea11c17756863),
    ];
    for (note, expected) in golden {
        let mut e = Engine::new(neutral_krs_kls_patch());
        e.note_on(note, 100);
        let mut buf = vec![0.0f32; 4410 * 2];
        e.render(&mut buf, 44100.0);
        let sum: u64 = buf
            .iter()
            .map(|&s| s.to_bits() as u64)
            .fold(0u64, |a, b| a.wrapping_mul(0x100000001b3).wrapping_add(b));
        assert_eq!(sum, expected, "neutral KRS/KLS render drifted at note {note}");
    }
}

/// UI 16 (pure FM tower): OP1 is the only carrier; silence the rest so a
/// single operator's KRS/KLS behaviour is measured in isolation.
fn single_carrier_patch(op0: OperatorPatch) -> Patch {
    let mut p = Patch::default();
    p.algorithm = 15;
    p.feedback = 3;
    p.volume = 80;
    p.operators[0] = op0;
    for o in p.operators.iter_mut().skip(1) {
        o.level1 = 0;
        o.level2 = 0;
        o.level3 = 0;
        o.level4 = 0;
    }
    p
}

#[test]
fn kls_high_register_roll_off_attenuates() {
    // -LIN roll-off above the C4 hinge (breakpoint 43): note 96 must be
    // much quieter than note 60 through the engine wiring, not just in
    // the scale_level unit test.
    let mut op = OperatorPatch::default();
    op.freq_coarse = 1;
    op.rate1 = 90;
    op.rate2 = 50;
    op.rate3 = 50;
    op.rate4 = 50;
    op.level1 = 89;
    op.level2 = 69;
    op.level3 = 49;
    op.level4 = 0;
    op.kls_breakpoint = 43;
    op.kls_right_depth = 99;
    op.kls_right_curve = 0; // -LIN
    let p = single_carrier_patch(op);
    let peak_at = |note: u8| {
        let mut e = Engine::new(p.clone());
        e.note_on(note, 100);
        let mut buf = vec![0.0f32; 4410 * 2];
        e.render(&mut buf, 44100.0);
        wav::Stats::compute(&buf).peak
    };
    let low = peak_at(60);
    let high = peak_at(96);
    assert!(low > 0.05, "hinge note should be loud: {low}");
    assert!(
        high < low / 4.0,
        "KLS roll-off too weak through the engine: {high} vs {low}"
    );
}

#[test]
fn krs_makes_high_notes_attack_faster() {
    // Full KRS depth on a slow attack: the high note's envelope must reach
    // audible level sooner than the low note's (engine -> envelope wiring).
    let mut op = OperatorPatch::default();
    op.freq_coarse = 1;
    op.rate1 = 15; // deliberately slow attack
    op.rate2 = 50;
    op.rate3 = 50;
    op.rate4 = 50;
    op.level1 = 89;
    op.level2 = 69;
    op.level3 = 49;
    op.level4 = 0;
    op.rate_scaling = 7;
    let p = single_carrier_patch(op);
    let peak_at = |note: u8| {
        let mut e = Engine::new(p.clone());
        e.note_on(note, 100);
        // 0.2 s: the high note finishes its attack, the low one is still ramping.
        let mut buf = vec![0.0f32; 8820 * 2];
        e.render(&mut buf, 44100.0);
        wav::Stats::compute(&buf).peak
    };
    let low = peak_at(60);
    let high = peak_at(96);
    assert!(
        high > low * 2.0,
        "KRS did not speed up the high note: {high} vs {low}"
    );
}