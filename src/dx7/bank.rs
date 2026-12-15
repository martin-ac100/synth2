//! The factory instrument bank: 128 instruments across five groups.
//!
//! The embedded [`factory_bank`] is the canonical definition and the seed for
//! the on-disk bank directory: `synth2-server --export-bank [DIR]` writes one
//! JSON file per instrument (default `instruments/`), and the server loads
//! that directory at startup (`--bank DIR`, default `instruments/`) so every
//! definition is an external, editable, loadable and saveable file. When the
//! directory is missing, empty or unreadable, the embedded bank is used
//! instead — the server always has a full bank.
//!
//! Groups (display order): piano, e.piano, organ, strings, synth. The first
//! entries of each group are the classic hand-crafted presets from
//! [`PRESETS`], so the legacy sounds stay reachable by name.

use std::path::{Path, PathBuf};

use crate::dx7::patch::{OperatorPatch, Patch, PRESETS};
use crate::edit::sanitize_name;

/// Instrument groups, in factory-bank display order.
pub const GROUPS: [&str; 5] = ["piano", "e.piano", "organ", "strings", "synth"];

/// Group index of a group name, or `None` for unknown/empty groups.
pub fn group_index(group: &str) -> Option<usize> {
    GROUPS.iter().position(|g| *g == group)
}

/// Operator waveform indices used across the bank (tables: dx7/operator.rs).
const W_SINE: u8 = 1;
/// Saw: all harmonics 1..=32 at 1/k — the sharp synth workhorse.
const W_SAW: u8 = 33;
/// Square: odd harmonics 1..=31.
const W_SQUARE: u8 = 34;
/// Pulse, 25% duty — thin nasal lead timbre.
const W_PULSE: u8 = 35;

/// A silent operator (all envelope levels zero).
fn silent() -> OperatorPatch {
    OperatorPatch {
        level1: 0,
        level2: 0,
        level3: 0,
        level4: 0,
        ..OperatorPatch::default()
    }
}

// ─────────────────────────────────────────────────────────────── piano ───

/// One piano voice recipe: tine/modulator ratio + index, envelope times and
/// the sparkle partial. All voices use algorithm 2 (UI 2: OP1+OP3 carriers,
/// OP2 modulator with feedback) — the classic DX7 piano topology.
#[derive(Clone, Copy)]
struct PianoSpec {
    name: &'static str,
    mod_c: u8,
    mod_f: u8,
    mod_l: u8,
    att: u8,
    dec: u8,
    spk_c: u8,
    spk_l: u8,
    kvs: u8,
    vol: u8,
}

fn build_piano(s: &PianoSpec) -> Patch {
    let dec = s.dec;
    Patch {
        name: s.name.into(),
        group: "piano".into(),
        algorithm: 1, // UI 2
        feedback: 5,
        lfo_speed: 30,
        lfo_delay: 0,
        lfo_amd: 0,
        lfo_pmd: 3,
        lfo_wave: 4,
        volume: s.vol,
        operators: [
            // OP1 carrier: fundamental, velocity-driven brightness
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: s.att, rate2: dec, rate3: dec.saturating_sub(24).max(20), rate4: dec.saturating_sub(14).max(22), level1: 74, level2: 52, level3: 36, level4: 12, velocity: s.kvs, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP2 modulator (tine ratio) with feedback: the hammer transient
            OperatorPatch { freq_coarse: s.mod_c, freq_fine: s.mod_f, detune: 0, waveform: 1, rate1: s.att.saturating_add(4).min(95), rate2: dec.saturating_add(6).min(95), rate3: dec.saturating_sub(18).max(16), rate4: dec.saturating_sub(10).max(18), level1: s.mod_l, level2: 40, level3: 24, level4: 8, velocity: s.kvs.saturating_add(1).min(7), ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP3 sparkle carrier, slightly detuned for width
            OperatorPatch { freq_coarse: s.spk_c, freq_fine: 0, detune: 2, waveform: 1, rate1: s.att.saturating_add(6).min(97), rate2: dec.saturating_sub(10).max(22), rate3: dec.saturating_sub(26).max(18), rate4: dec.saturating_sub(18).max(20), level1: s.spk_l, level2: 22, level3: 10, level4: 4, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            silent(),
            silent(),
            silent(),
        ],
    }
}

fn piano_bank() -> Vec<Patch> {
    const SPECS: [PianoSpec; 26] = [
        PianoSpec { name: "GRAND 1", mod_c: 3, mod_f: 50, mod_l: 57, att: 72, dec: 48, spk_c: 7, spk_l: 39, kvs: 5, vol: 80 },
        PianoSpec { name: "GRAND 2", mod_c: 3, mod_f: 50, mod_l: 52, att: 70, dec: 44, spk_c: 7, spk_l: 34, kvs: 5, vol: 78 },
        PianoSpec { name: "GRAND 3", mod_c: 3, mod_f: 50, mod_l: 62, att: 76, dec: 52, spk_c: 9, spk_l: 42, kvs: 6, vol: 82 },
        PianoSpec { name: "WARM GRAND", mod_c: 3, mod_f: 50, mod_l: 45, att: 66, dec: 40, spk_c: 5, spk_l: 28, kvs: 4, vol: 76 },
        PianoSpec { name: "BRIGHT GRAND", mod_c: 3, mod_f: 50, mod_l: 68, att: 78, dec: 54, spk_c: 9, spk_l: 45, kvs: 6, vol: 84 },
        PianoSpec { name: "FELT GRAND", mod_c: 3, mod_f: 50, mod_l: 38, att: 60, dec: 36, spk_c: 5, spk_l: 22, kvs: 3, vol: 72 },
        PianoSpec { name: "ROOM GRAND", mod_c: 3, mod_f: 50, mod_l: 48, att: 68, dec: 50, spk_c: 7, spk_l: 30, kvs: 4, vol: 74 },
        PianoSpec { name: "CINEMATIC PIANO", mod_c: 3, mod_f: 50, mod_l: 50, att: 70, dec: 62, spk_c: 7, spk_l: 36, kvs: 5, vol: 78 },
        PianoSpec { name: "DARK PIANO", mod_c: 2, mod_f: 71, mod_l: 42, att: 64, dec: 42, spk_c: 5, spk_l: 24, kvs: 3, vol: 74 },
        PianoSpec { name: "SHIMMER PIANO", mod_c: 3, mod_f: 50, mod_l: 55, att: 72, dec: 46, spk_c: 9, spk_l: 40, kvs: 5, vol: 78 },
        PianoSpec { name: "UPRIGHT 1", mod_c: 3, mod_f: 50, mod_l: 44, att: 74, dec: 38, spk_c: 5, spk_l: 26, kvs: 4, vol: 74 },
        PianoSpec { name: "UPRIGHT 2", mod_c: 3, mod_f: 50, mod_l: 40, att: 72, dec: 34, spk_c: 5, spk_l: 22, kvs: 4, vol: 72 },
        PianoSpec { name: "UPRIGHT WARM", mod_c: 2, mod_f: 84, mod_l: 38, att: 68, dec: 36, spk_c: 5, spk_l: 20, kvs: 3, vol: 72 },
        PianoSpec { name: "FELT UPRIGHT", mod_c: 3, mod_f: 50, mod_l: 32, att: 64, dec: 30, spk_c: 5, spk_l: 18, kvs: 3, vol: 70 },
        PianoSpec { name: "STUDIO UPRIGHT", mod_c: 3, mod_f: 50, mod_l: 46, att: 76, dec: 40, spk_c: 7, spk_l: 28, kvs: 5, vol: 76 },
        PianoSpec { name: "MUTED UPRIGHT", mod_c: 2, mod_f: 59, mod_l: 36, att: 70, dec: 32, spk_c: 5, spk_l: 20, kvs: 3, vol: 70 },
        PianoSpec { name: "PREPARED PIANO", mod_c: 7, mod_f: 37, mod_l: 58, att: 74, dec: 44, spk_c: 11, spk_l: 34, kvs: 5, vol: 78 },
        PianoSpec { name: "HYBRID PIANO", mod_c: 3, mod_f: 50, mod_l: 56, att: 74, dec: 48, spk_c: 9, spk_l: 38, kvs: 5, vol: 78 },
        PianoSpec { name: "BELL PIANO", mod_c: 14, mod_f: 0, mod_l: 60, att: 80, dec: 50, spk_c: 21, spk_l: 30, kvs: 6, vol: 80 },
        PianoSpec { name: "GLITTER PIANO", mod_c: 5, mod_f: 0, mod_l: 58, att: 78, dec: 48, spk_c: 14, spk_l: 36, kvs: 6, vol: 80 },
        PianoSpec { name: "TOY PIANO", mod_c: 5, mod_f: 0, mod_l: 54, att: 82, dec: 40, spk_c: 9, spk_l: 32, kvs: 6, vol: 76 },
        PianoSpec { name: "SALOON PIANO", mod_c: 3, mod_f: 50, mod_l: 42, att: 70, dec: 42, spk_c: 5, spk_l: 26, kvs: 4, vol: 74 },
        PianoSpec { name: "HALL PIANO", mod_c: 3, mod_f: 50, mod_l: 52, att: 72, dec: 56, spk_c: 7, spk_l: 34, kvs: 5, vol: 78 },
        PianoSpec { name: "LOW GRAND", mod_c: 3, mod_f: 50, mod_l: 44, att: 68, dec: 46, spk_c: 5, spk_l: 26, kvs: 4, vol: 76 },
        PianoSpec { name: "SPARKLE GRAND", mod_c: 3, mod_f: 50, mod_l: 54, att: 74, dec: 48, spk_c: 14, spk_l: 40, kvs: 6, vol: 80 },
        PianoSpec { name: "DREAM PIANO", mod_c: 3, mod_f: 50, mod_l: 46, att: 66, dec: 52, spk_c: 7, spk_l: 30, kvs: 4, vol: 74 },
    ];
    SPECS.iter().map(build_piano).collect()
}

// ───────────────────────────────────────────────────────────── e.piano ───

/// One electric-piano recipe: tine ratio/index, tremolo (LFO AMD) and pitch
/// vibrato (LFO PMD) depths. Algorithm 2 (UI 2) throughout; `mod_w` colours
/// the tine modulator (sine for classic tines, square for buzzy clav/harp).
#[derive(Clone, Copy)]
struct EpSpec {
    name: &'static str,
    mod_c: u8,
    mod_f: u8,
    mod_l: u8,
    mod_w: u8,
    att: u8,
    dec: u8,
    amd: u8,
    pmd: u8,
    lfo_speed: u8,
    lfo_delay: u8,
    fb: u8,
    kvs: u8,
    vol: u8,
}

fn build_ep(s: &EpSpec) -> Patch {
    let dec = s.dec;
    Patch {
        name: s.name.into(),
        group: "e.piano".into(),
        algorithm: 1, // UI 2
        feedback: s.fb,
        lfo_speed: s.lfo_speed,
        lfo_delay: s.lfo_delay,
        lfo_amd: s.amd,
        lfo_pmd: s.pmd,
        lfo_wave: 4,
        volume: s.vol,
        operators: [
            // OP1 carrier with tremolo sensitivity
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: s.att, rate2: dec, rate3: dec.saturating_sub(22).max(18), rate4: dec.saturating_sub(12).max(20), level1: 72, level2: 50, level3: 34, level4: 11, velocity: s.kvs, ams: if s.amd > 0 { 2 } else { 0 }, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP2 tine modulator with feedback
            OperatorPatch { freq_coarse: s.mod_c, freq_fine: s.mod_f, detune: 0, waveform: s.mod_w, rate1: s.att.saturating_add(4).min(95), rate2: dec.saturating_add(6).min(95), rate3: dec.saturating_sub(16).max(14), rate4: dec.saturating_sub(8).max(16), level1: s.mod_l, level2: 38, level3: 22, level4: 7, velocity: s.kvs.saturating_add(1).min(7), ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            silent(),
            silent(),
            silent(),
            silent(),
        ],
    }
}

fn epiano_bank() -> Vec<Patch> {
    let mut bank: Vec<Patch> = vec![PRESETS[0].clone()]; // E.PIANO 1 (legacy)
    const SPECS: [EpSpec; 24] = [
        EpSpec { name: "CHORUS E.PIANO", mod_c: 3, mod_f: 50, mod_l: 54, mod_w: W_SINE, att: 74, dec: 46, amd: 0, pmd: 6, lfo_speed: 30, lfo_delay: 10, fb: 5, kvs: 5, vol: 78 },
        EpSpec { name: "TREMOLO E.PIANO", mod_c: 3, mod_f: 50, mod_l: 52, mod_w: W_SINE, att: 72, dec: 44, amd: 22, pmd: 0, lfo_speed: 40, lfo_delay: 0, fb: 5, kvs: 5, vol: 76 },
        EpSpec { name: "WARM E.PIANO", mod_c: 3, mod_f: 50, mod_l: 44, mod_w: W_SINE, att: 70, dec: 40, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 4, kvs: 4, vol: 74 },
        EpSpec { name: "BELL E.PIANO", mod_c: 14, mod_f: 0, mod_l: 58, mod_w: W_SINE, att: 78, dec: 48, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 6, kvs: 5, vol: 76 },
        EpSpec { name: "TWANG E.PIANO", mod_c: 14, mod_f: 0, mod_l: 62, mod_w: W_SINE, att: 80, dec: 52, amd: 0, pmd: 2, lfo_speed: 28, lfo_delay: 8, fb: 6, kvs: 6, vol: 78 },
        EpSpec { name: "CLAVINET", mod_c: 1, mod_f: 0, mod_l: 70, mod_w: W_SQUARE, att: 85, dec: 55, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 7, kvs: 6, vol: 76 },
        EpSpec { name: "SUITCASE EP", mod_c: 3, mod_f: 50, mod_l: 48, mod_w: W_SINE, att: 72, dec: 42, amd: 12, pmd: 0, lfo_speed: 36, lfo_delay: 0, fb: 4, kvs: 4, vol: 72 },
        EpSpec { name: "SWEEP EP", mod_c: 3, mod_f: 50, mod_l: 50, mod_w: W_SINE, att: 72, dec: 44, amd: 0, pmd: 10, lfo_speed: 32, lfo_delay: 20, fb: 5, kvs: 5, vol: 74 },
        EpSpec { name: "FUNK EP", mod_c: 2, mod_f: 0, mod_l: 64, mod_w: W_SINE, att: 82, dec: 48, amd: 8, pmd: 0, lfo_speed: 44, lfo_delay: 0, fb: 6, kvs: 6, vol: 76 },
        EpSpec { name: "SOFT EP", mod_c: 3, mod_f: 50, mod_l: 40, mod_w: W_SINE, att: 68, dec: 38, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 4, kvs: 3, vol: 70 },
        EpSpec { name: "HARPSICHORD", mod_c: 7, mod_f: 0, mod_l: 60, mod_w: W_SQUARE, att: 88, dec: 62, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 6, kvs: 6, vol: 76 },
        EpSpec { name: "VELVET EP", mod_c: 3, mod_f: 50, mod_l: 46, mod_w: W_SINE, att: 70, dec: 42, amd: 0, pmd: 4, lfo_speed: 28, lfo_delay: 12, fb: 4, kvs: 4, vol: 74 },
        EpSpec { name: "CRYSTAL EP", mod_c: 21, mod_f: 50, mod_l: 56, mod_w: W_SINE, att: 76, dec: 50, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 5, kvs: 5, vol: 76 },
        EpSpec { name: "MIDNIGHT EP", mod_c: 3, mod_f: 50, mod_l: 42, mod_w: W_SINE, att: 66, dec: 44, amd: 0, pmd: 8, lfo_speed: 26, lfo_delay: 15, fb: 4, kvs: 4, vol: 72 },
        EpSpec { name: "SUNBURST EP", mod_c: 5, mod_f: 0, mod_l: 58, mod_w: W_SINE, att: 78, dec: 46, amd: 0, pmd: 3, lfo_speed: 30, lfo_delay: 6, fb: 5, kvs: 5, vol: 78 },
        EpSpec { name: "COSMIC EP", mod_c: 3, mod_f: 50, mod_l: 48, mod_w: W_SINE, att: 64, dec: 50, amd: 0, pmd: 12, lfo_speed: 25, lfo_delay: 30, fb: 4, kvs: 4, vol: 72 },
        EpSpec { name: "ROYAL EP", mod_c: 3, mod_f: 50, mod_l: 52, mod_w: W_SINE, att: 74, dec: 46, amd: 0, pmd: 5, lfo_speed: 30, lfo_delay: 10, fb: 5, kvs: 5, vol: 76 },
        EpSpec { name: "SILVER EP", mod_c: 7, mod_f: 0, mod_l: 54, mod_w: W_SINE, att: 76, dec: 44, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 5, kvs: 5, vol: 74 },
        EpSpec { name: "DARK EP", mod_c: 2, mod_f: 71, mod_l: 40, mod_w: W_SINE, att: 66, dec: 40, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 4, kvs: 3, vol: 72 },
        EpSpec { name: "BRIGHT EP", mod_c: 5, mod_f: 50, mod_l: 60, mod_w: W_SINE, att: 80, dec: 48, amd: 0, pmd: 0, lfo_speed: 30, lfo_delay: 0, fb: 6, kvs: 6, vol: 78 },
        EpSpec { name: "FAT EP", mod_c: 3, mod_f: 50, mod_l: 56, mod_w: W_SINE, att: 72, dec: 44, amd: 0, pmd: 6, lfo_speed: 29, lfo_delay: 14, fb: 5, kvs: 5, vol: 76 },
        EpSpec { name: "CHIME EP", mod_c: 14, mod_f: 50, mod_l: 54, mod_w: W_SINE, att: 78, dec: 46, amd: 6, pmd: 0, lfo_speed: 42, lfo_delay: 0, fb: 5, kvs: 5, vol: 74 },
        EpSpec { name: "GLASS EP", mod_c: 9, mod_f: 0, mod_l: 56, mod_w: W_SINE, att: 78, dec: 46, amd: 0, pmd: 4, lfo_speed: 30, lfo_delay: 8, fb: 5, kvs: 5, vol: 74 },
        EpSpec { name: "WOBBLE EP", mod_c: 3, mod_f: 50, mod_l: 48, mod_w: W_SINE, att: 70, dec: 42, amd: 0, pmd: 16, lfo_speed: 35, lfo_delay: 5, fb: 4, kvs: 4, vol: 72 },
    ];
    bank.extend(SPECS.iter().map(build_ep));
    // A tower-topology EP: genuinely fatter than the two-op voices above.
    bank.push(build_tower(&TowerSpec {
        name: "TOWER EP", group: "e.piano", w: W_SINE, fb: 5, bright: 60,
        att: 70, dec: 46, rel: 44, pmd: 6, speed: 26, delay: 10, vol: 76,
    }));
    bank
}

// ────────────────────────────────────────────────────────────── organ ───

/// One drawbar-organ recipe: five additive sine drawbars (16', 8', 4',
/// 2 2/3', 2') on algorithm 24 (UI 24: OP1..OP5 carriers, OP6 silenced),
/// optional Leslie-style rotation (LFO PMD + per-op AMD) and tremolo.
#[derive(Clone, Copy)]
struct OrganSpec {
    name: &'static str,
    l16: u8,
    l8: u8,
    l4: u8,
    l267: u8,
    l2: u8,
    det: i8,
    kvs: u8,
    amd: u8,
    pmd: u8,
    lfo_speed: u8,
    wave: u8,
    att: u8,
    rel: u8,
    vol: u8,
}

fn build_organ(s: &OrganSpec) -> Patch {
    // Flat sustained envelope per drawbar: quick key-on, no decay, hold.
    let drawbar = |fc: u8, det: i8, level: u8, kvs: u8, ams: u8| OperatorPatch {
        freq_coarse: fc,
        freq_fine: 0,
        detune: det,
        waveform: 1,
        rate1: s.att,
        rate2: 30,
        rate3: 30,
        rate4: s.rel,
        level1: level,
        level2: level,
        level3: level,
        level4: 0,
        velocity: kvs,
        ams,
        rate_scaling: 0,
        kls_breakpoint: 0,
        kls_left_depth: 0,
        kls_right_depth: 0,
        kls_left_curve: 0,
        kls_right_curve: 0,
    };
    Patch {
        name: s.name.into(),
        group: "organ".into(),
        algorithm: 23, // UI 24: carriers OP1..OP5; OP6 silenced
        feedback: 0,
        lfo_speed: s.lfo_speed,
        lfo_delay: 0,
        lfo_amd: s.amd,
        lfo_pmd: s.pmd,
        lfo_wave: s.wave,
        volume: s.vol,
        operators: [
            // 16' sub-octave
            drawbar(0, 0, s.l16, s.kvs, 0),
            // 8' fundamental
            drawbar(1, 0, s.l8, s.kvs, 0),
            // 4' — upper drawbars carry the Leslie rotation
            drawbar(2, s.det, s.l4, s.kvs, if s.amd > 0 || s.pmd > 0 { 2 } else { 0 }),
            // 2 2/3'
            drawbar(3, -s.det, s.l267, s.kvs, if s.amd > 0 || s.pmd > 0 { 2 } else { 0 }),
            // 2'
            drawbar(4, 0, s.l2, s.kvs, if s.amd > 0 || s.pmd > 0 { 2 } else { 0 }),
            silent(),
        ],
    }
}

fn organ_bank() -> Vec<Patch> {
    let mut bank: Vec<Patch> = vec![PRESETS[5].clone()]; // LIVE FOREVER ORGAN (legacy)
    const SPECS: [OrganSpec; 25] = [
        OrganSpec { name: "CHURCH ORGAN", l16: 71, l8: 77, l4: 63, l267: 53, l2: 43, det: 1, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 82, rel: 58, vol: 74 },
        OrganSpec { name: "CATHEDRAL ORGAN", l16: 77, l8: 80, l4: 66, l267: 56, l2: 46, det: 1, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 80, rel: 62, vol: 78 },
        OrganSpec { name: "PIPED ORGAN", l16: 68, l8: 74, l4: 60, l267: 50, l2: 40, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 78, rel: 60, vol: 72 },
        OrganSpec { name: "GREAT ORGAN", l16: 60, l8: 72, l4: 58, l267: 48, l2: 38, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 80, rel: 56, vol: 70 },
        OrganSpec { name: "CHOIR ORGAN", l16: 40, l8: 68, l4: 62, l267: 52, l2: 42, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 76, rel: 54, vol: 68 },
        OrganSpec { name: "PEDAL ORGAN", l16: 77, l8: 60, l4: 40, l267: 20, l2: 10, det: 0, kvs: 2, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 84, rel: 60, vol: 72 },
        OrganSpec { name: "SWELL ORGAN", l16: 55, l8: 70, l4: 64, l267: 54, l2: 44, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 72, rel: 52, vol: 68 },
        OrganSpec { name: "ROTO ORGAN", l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 8, lfo_speed: 30, wave: 4, att: 78, rel: 54, vol: 70 },
        OrganSpec { name: "ROTO FAST", l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 10, lfo_speed: 55, wave: 4, att: 78, rel: 50, vol: 70 },
        OrganSpec { name: "ROTO SLOW", l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 6, lfo_speed: 18, wave: 4, att: 78, rel: 56, vol: 70 },
        OrganSpec { name: "JAZZ ORGAN", l16: 40, l8: 70, l4: 55, l267: 45, l2: 35, det: 1, kvs: 4, amd: 0, pmd: 6, lfo_speed: 32, wave: 4, att: 82, rel: 50, vol: 68 },
        OrganSpec { name: "GOSPEL ORGAN", l16: 65, l8: 78, l4: 66, l267: 56, l2: 46, det: 1, kvs: 5, amd: 0, pmd: 4, lfo_speed: 28, wave: 4, att: 84, rel: 54, vol: 74 },
        OrganSpec { name: "BLUES ORGAN", l16: 45, l8: 68, l4: 52, l267: 42, l2: 32, det: 1, kvs: 4, amd: 0, pmd: 8, lfo_speed: 36, wave: 4, att: 82, rel: 48, vol: 66 },
        OrganSpec { name: "SOUL ORGAN", l16: 50, l8: 72, l4: 58, l267: 48, l2: 38, det: 0, kvs: 4, amd: 14, pmd: 0, lfo_speed: 40, wave: 4, att: 80, rel: 48, vol: 70 },
        OrganSpec { name: "COMBO ORGAN", l16: 42, l8: 66, l4: 54, l267: 44, l2: 34, det: 1, kvs: 3, amd: 0, pmd: 5, lfo_speed: 30, wave: 4, att: 80, rel: 50, vol: 66 },
        OrganSpec { name: "DRAWBAR 880", l16: 70, l8: 70, l4: 60, l267: 50, l2: 40, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 80, rel: 56, vol: 72 },
        OrganSpec { name: "FAT ORGAN", l16: 77, l8: 77, l4: 66, l267: 56, l2: 46, det: 2, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 78, rel: 58, vol: 76 },
        OrganSpec { name: "SMALL ORGAN", l16: 20, l8: 58, l4: 50, l267: 40, l2: 30, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 80, rel: 48, vol: 62 },
        OrganSpec { name: "PRACTICE ORGAN", l16: 30, l8: 62, l4: 52, l267: 42, l2: 32, det: 0, kvs: 2, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 80, rel: 48, vol: 64 },
        OrganSpec { name: "CHORUS ORGAN", l16: 45, l8: 68, l4: 60, l267: 50, l2: 40, det: 2, kvs: 3, amd: 0, pmd: 4, lfo_speed: 26, wave: 4, att: 76, rel: 52, vol: 68 },
        OrganSpec { name: "TREMOLO ORGAN", l16: 50, l8: 66, l4: 56, l267: 46, l2: 36, det: 0, kvs: 3, amd: 20, pmd: 0, lfo_speed: 45, wave: 3, att: 78, rel: 48, vol: 68 },
        OrganSpec { name: "SPIN ORGAN", l16: 48, l8: 64, l4: 56, l267: 46, l2: 36, det: 1, kvs: 3, amd: 10, pmd: 12, lfo_speed: 42, wave: 4, att: 78, rel: 50, vol: 68 },
        OrganSpec { name: "BAROQUE ORGAN", l16: 62, l8: 70, l4: 58, l267: 48, l2: 38, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 76, rel: 58, vol: 70 },
        OrganSpec { name: "SYMPHONIC ORGAN", l16: 72, l8: 76, l4: 64, l267: 54, l2: 44, det: 1, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 76, rel: 60, vol: 74 },
        OrganSpec { name: "FLUTE ORGAN", l16: 25, l8: 55, l4: 62, l267: 52, l2: 42, det: 0, kvs: 3, amd: 0, pmd: 0, lfo_speed: 22, wave: 4, att: 76, rel: 52, vol: 66 },
    ];
    bank.extend(SPECS.iter().map(build_organ));
    bank
}

// ─────────────────────────────────────────────────────────── strings ───

/// One ensemble-strings recipe: slow attack, detuned unisons on algorithm
/// 19 (UI 19: OP2→OP1, OP3→OP2, OP6→OP4+OP5) with light vibrato and
/// optional tremolo (LFO AMD on the carriers).
#[derive(Clone, Copy)]
struct StringSpec {
    name: &'static str,
    att: u8,
    dec: u8,
    bright: u8,
    sus: u8,
    pmd: u8,
    amd: u8,
    lfo_speed: u8,
    lfo_delay: u8,
    det: i8,
    vol: u8,
}

fn build_string(s: &StringSpec) -> Patch {
    let det = s.det;
    Patch {
        name: s.name.into(),
        group: "strings".into(),
        algorithm: 18, // UI 19: OP2->OP1, OP3->OP2, OP6->OP4+OP5
        feedback: 2,
        lfo_speed: s.lfo_speed,
        lfo_delay: s.lfo_delay,
        lfo_amd: s.amd,
        lfo_pmd: s.pmd,
        lfo_wave: 4,
        volume: s.vol,
        operators: [
            // OP1 carrier: the body, slow swell; tremolo lands here
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: s.att, rate2: s.dec, rate3: 26, rate4: 30, level1: 74, level2: s.sus, level3: s.sus.saturating_mul(7) / 10, level4: 18, velocity: 2, ams: if s.amd > 0 { 2 } else { 0 }, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP2 modulator: brightness index
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: det, waveform: 1, rate1: s.att, rate2: s.dec, rate3: 26, rate4: 30, level1: s.bright, level2: s.bright.saturating_mul(6) / 10, level3: s.bright.saturating_mul(4) / 10, level4: 10, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP3 sub-octave glue
            OperatorPatch { freq_coarse: 0, freq_fine: 50, detune: -det, waveform: 1, rate1: s.att, rate2: s.dec, rate3: 27, rate4: 31, level1: 44, level2: s.sus.saturating_mul(6) / 10, level3: s.sus.saturating_mul(4) / 10, level4: 9, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP4 carrier 2x, detuned down: unison width
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: -det, waveform: 1, rate1: s.att, rate2: s.dec, rate3: 27, rate4: 31, level1: 54, level2: s.sus.saturating_mul(7) / 10, level3: s.sus.saturating_mul(5) / 10, level4: 14, velocity: 0, ams: if s.amd > 0 { 2 } else { 0 }, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP5 carrier 2x, detuned up: unison width
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: det + 1, waveform: 1, rate1: s.att, rate2: s.dec, rate3: 27, rate4: 31, level1: 51, level2: s.sus.saturating_mul(7) / 10, level3: s.sus.saturating_mul(5) / 10, level4: 13, velocity: 0, ams: if s.amd > 0 { 2 } else { 0 }, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP6 modulator 4x, feedback: upper sheen into OP4/OP5
            OperatorPatch { freq_coarse: 4, freq_fine: 0, detune: 0, waveform: 1, rate1: s.att, rate2: s.dec, rate3: 27, rate4: 31, level1: 49, level2: s.bright.saturating_mul(5) / 10, level3: s.bright.saturating_mul(3) / 10, level4: 11, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
        ],
    }
}

fn strings_bank() -> Vec<Patch> {
    const SPECS: [StringSpec; 24] = [
        StringSpec { name: "WARM STRINGS", att: 35, dec: 30, bright: 51, sus: 59, pmd: 6, amd: 0, lfo_speed: 28, lfo_delay: 15, det: 3, vol: 72 },
        StringSpec { name: "SYNTH STRINGS", att: 30, dec: 28, bright: 58, sus: 61, pmd: 8, amd: 0, lfo_speed: 30, lfo_delay: 12, det: 4, vol: 74 },
        StringSpec { name: "FULL STRINGS", att: 32, dec: 29, bright: 54, sus: 60, pmd: 5, amd: 0, lfo_speed: 26, lfo_delay: 18, det: 3, vol: 74 },
        StringSpec { name: "CHAMBER STRINGS", att: 38, dec: 31, bright: 48, sus: 57, pmd: 4, amd: 0, lfo_speed: 24, lfo_delay: 20, det: 2, vol: 70 },
        StringSpec { name: "SOLO VIOLIN", att: 40, dec: 30, bright: 62, sus: 58, pmd: 9, amd: 0, lfo_speed: 32, lfo_delay: 10, det: 2, vol: 72 },
        StringSpec { name: "SOLO CELLO", att: 42, dec: 32, bright: 46, sus: 56, pmd: 8, amd: 0, lfo_speed: 30, lfo_delay: 12, det: 2, vol: 70 },
        StringSpec { name: "VIOLIN SECTION", att: 34, dec: 29, bright: 56, sus: 59, pmd: 6, amd: 0, lfo_speed: 28, lfo_delay: 15, det: 3, vol: 72 },
        StringSpec { name: "CELLO CHOIR", att: 36, dec: 31, bright: 44, sus: 55, pmd: 6, amd: 0, lfo_speed: 26, lfo_delay: 18, det: 2, vol: 70 },
        StringSpec { name: "DOUBLE BASS", att: 40, dec: 33, bright: 38, sus: 52, pmd: 4, amd: 0, lfo_speed: 22, lfo_delay: 22, det: 1, vol: 68 },
        StringSpec { name: "VIOLA", att: 36, dec: 30, bright: 48, sus: 56, pmd: 5, amd: 0, lfo_speed: 26, lfo_delay: 18, det: 2, vol: 70 },
        StringSpec { name: "ENSEMBLE STRINGS", att: 33, dec: 29, bright: 52, sus: 59, pmd: 6, amd: 0, lfo_speed: 27, lfo_delay: 16, det: 4, vol: 72 },
        StringSpec { name: "TREMOLO STRINGS", att: 30, dec: 28, bright: 56, sus: 58, pmd: 0, amd: 18, lfo_speed: 50, lfo_delay: 0, det: 3, vol: 70 },
        StringSpec { name: "SUSTAINED VIOLINS", att: 30, dec: 26, bright: 50, sus: 62, pmd: 5, amd: 0, lfo_speed: 25, lfo_delay: 20, det: 3, vol: 72 },
        StringSpec { name: "PIZZICATO", att: 70, dec: 55, bright: 60, sus: 20, pmd: 0, amd: 0, lfo_speed: 30, lfo_delay: 0, det: 2, vol: 72 },
        StringSpec { name: "CRYSTAL STRINGS", att: 34, dec: 28, bright: 60, sus: 57, pmd: 10, amd: 0, lfo_speed: 30, lfo_delay: 14, det: 3, vol: 72 },
        StringSpec { name: "DARK STRINGS", att: 36, dec: 30, bright: 42, sus: 54, pmd: 4, amd: 0, lfo_speed: 24, lfo_delay: 20, det: 2, vol: 68 },
        StringSpec { name: "BRIGHT STRINGS", att: 32, dec: 28, bright: 64, sus: 60, pmd: 7, amd: 0, lfo_speed: 29, lfo_delay: 12, det: 3, vol: 74 },
        StringSpec { name: "WIDE STRINGS", att: 33, dec: 29, bright: 52, sus: 58, pmd: 5, amd: 0, lfo_speed: 26, lfo_delay: 18, det: 5, vol: 72 },
        StringSpec { name: "FAT STRINGS", att: 34, dec: 30, bright: 56, sus: 60, pmd: 6, amd: 0, lfo_speed: 27, lfo_delay: 15, det: 4, vol: 74 },
        StringSpec { name: "CINEMA STRINGS", att: 31, dec: 28, bright: 54, sus: 60, pmd: 7, amd: 0, lfo_speed: 28, lfo_delay: 14, det: 3, vol: 74 },
        StringSpec { name: "EPIC STRINGS", att: 28, dec: 27, bright: 60, sus: 62, pmd: 9, amd: 0, lfo_speed: 30, lfo_delay: 12, det: 4, vol: 76 },
        StringSpec { name: "STACCATO STRINGS", att: 62, dec: 48, bright: 62, sus: 14, pmd: 0, amd: 0, lfo_speed: 30, lfo_delay: 0, det: 2, vol: 72 },
        StringSpec { name: "SHIMMER STRINGS", att: 32, dec: 28, bright: 58, sus: 58, pmd: 12, amd: 0, lfo_speed: 32, lfo_delay: 20, det: 4, vol: 72 },
        StringSpec { name: "ANGEL STRINGS", att: 38, dec: 29, bright: 56, sus: 57, pmd: 12, amd: 0, lfo_speed: 26, lfo_delay: 24, det: 6, vol: 70 },
    ];
    SPECS.iter().map(build_string).collect()
}

// ───────────────────────────────────────────────────────────── synth ───

/// Sharp two-operator FM voice (UI 2: OP2 feedback-modulates the OP1
/// carrier; the remaining operators stay silent). Both operators share the
/// waveform `w` — sine, saw, square or pulse — so the timbre stays coherent;
/// `mod_fc`/`mod_l` set the modulator ratio and bite, `fb` the feedback grit.
#[derive(Clone, Copy)]
struct Fm2Spec {
    name: &'static str,
    group: &'static str,
    fb: u8,
    w: u8,
    mod_fc: u8,
    mod_f: u8,
    mod_l: u8,
    att: u8,
    dec: u8,
    sus: u8,
    rel: u8,
    kvs: u8,
    pmd: u8,
    speed: u8,
    delay: u8,
    vol: u8,
}

fn build_fm2(s: &Fm2Spec) -> Patch {
    Patch {
        name: s.name.into(),
        group: s.group.into(),
        algorithm: 1, // UI 2: OP2 -> OP1 with OP2 feedback
        feedback: s.fb,
        lfo_speed: s.speed,
        lfo_delay: s.delay,
        lfo_amd: 0,
        lfo_pmd: s.pmd,
        lfo_wave: 4,
        volume: s.vol,
        operators: [
            // OP1 carrier
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: s.w, rate1: s.att, rate2: s.dec, rate3: s.dec.saturating_sub(24).max(18), rate4: s.rel, level1: 76, level2: s.sus, level3: s.sus.saturating_mul(7) / 10, level4: 20, velocity: s.kvs, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP2 feedback modulator
            OperatorPatch { freq_coarse: s.mod_fc, freq_fine: s.mod_f, detune: 0, waveform: s.w, rate1: s.att.saturating_add(2).min(95), rate2: s.dec.saturating_add(4).min(95), rate3: s.dec.saturating_sub(18).max(16), rate4: s.rel.saturating_add(4).min(95), level1: s.mod_l, level2: 42, level3: 28, level4: 13, velocity: s.kvs.saturating_add(1).min(7), ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            silent(),
            silent(),
            silent(),
            silent(),
        ],
    }
}

/// UI 24 saw ensemble (the "supersaw" wall): five detuned saw carriers mixed
/// into one voice. OP6 is UI 24's only modulator and stays silent, so all
/// five carriers are pure and the detune fan-out (±7 cents max) sets the
/// width. `ratios` picks each voice's octave (0 sub, 1 unison, 2 octave).
#[derive(Clone, Copy)]
struct SupersawSpec {
    name: &'static str,
    ratios: [u8; 5],
    spread: i8,
    att: u8,
    dec: u8,
    sus: u8,
    rel: u8,
    pmd: u8,
    speed: u8,
    delay: u8,
    vol: u8,
}

fn build_supersaw(s: &SupersawSpec) -> Patch {
    let sp = s.spread.clamp(1, 7);
    // Fan-out keeps every voice inside the ±7-cent detune limit.
    let dets = [0i8, sp, -sp, sp - 1, 1 - sp];
    let levels = [66u8, 58, 58, 50, 50];
    let voice = |fc: u8, det: i8, level: u8, vel: u8| OperatorPatch {
        freq_coarse: fc,
        freq_fine: 0,
        detune: det,
        waveform: W_SAW,
        rate1: s.att,
        rate2: s.dec,
        rate3: 26,
        rate4: s.rel,
        level1: level,
        level2: s.sus,
        level3: s.sus.saturating_mul(7) / 10,
        level4: 22,
        velocity: vel,
        ams: 0,
        rate_scaling: 0,
        kls_breakpoint: 0,
        kls_left_depth: 0,
        kls_right_depth: 0,
        kls_left_curve: 0,
        kls_right_curve: 0,
    };
    Patch {
        name: s.name.into(),
        group: "synth".into(),
        algorithm: 23, // UI 24: OP1..OP5 carriers; OP6 (modulator) silent
        feedback: 0,
        lfo_speed: s.speed,
        lfo_delay: s.delay,
        lfo_amd: 0,
        lfo_pmd: s.pmd,
        lfo_wave: 4,
        volume: s.vol,
        operators: [
            voice(s.ratios[0], dets[0], levels[0], 5),
            voice(s.ratios[1], dets[1], levels[1], 0),
            voice(s.ratios[2], dets[2], levels[2], 0),
            voice(s.ratios[3], dets[3], levels[3], 0),
            voice(s.ratios[4], dets[4], levels[4], 0),
            silent(),
        ],
    }
}

/// UI 16 FM tower: OP6→OP5→OP4→OP3→OP2 stack into the OP1 carrier (feedback
/// on OP6). Every operator uses waveform `w`, so a saw table makes a sharp
/// stack while sine stays classic.
#[derive(Clone, Copy)]
struct TowerSpec {
    name: &'static str,
    group: &'static str,
    w: u8,
    fb: u8,
    bright: u8, // OP2 level: the tower's bite
    att: u8,
    dec: u8,
    rel: u8,
    pmd: u8,
    speed: u8,
    delay: u8,
    vol: u8,
}

fn build_tower(s: &TowerSpec) -> Patch {
    Patch {
        name: s.name.into(),
        group: s.group.into(),
        algorithm: 15, // UI 16: pure FM tower into OP1
        feedback: s.fb,
        lfo_speed: s.speed,
        lfo_delay: s.delay,
        lfo_amd: 0,
        lfo_pmd: s.pmd,
        lfo_wave: 4,
        volume: s.vol,
        operators: [
            // OP1 carrier
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: s.w, rate1: s.att, rate2: s.dec, rate3: s.dec.saturating_sub(12).max(30), rate4: s.rel, level1: 77, level2: 61, level3: 47, level4: 29, velocity: 7, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP2 tower root (2x)
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: s.w, rate1: s.att.saturating_add(2).min(95), rate2: s.dec.saturating_add(4).min(95), rate3: s.dec.saturating_sub(10).max(30), rate4: s.rel.saturating_add(2).min(95), level1: s.bright, level2: 44, level3: 31, level4: 17, velocity: 5, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP3 (1x)
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: s.w, rate1: s.att.saturating_add(4).min(95), rate2: s.dec.saturating_add(6).min(95), rate3: s.dec.saturating_sub(8).max(28), rate4: s.rel.saturating_add(4).min(95), level1: 49, level2: 35, level3: 24, level4: 13, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP4 (4x)
            OperatorPatch { freq_coarse: 4, freq_fine: 0, detune: 0, waveform: s.w, rate1: s.att.saturating_add(6).min(95), rate2: s.dec.saturating_add(8).min(95), rate3: s.dec.saturating_sub(6).max(26), rate4: s.rel.saturating_add(6).min(95), level1: 44, level2: 31, level3: 21, level4: 11, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP5 (2x + fine)
            OperatorPatch { freq_coarse: 2, freq_fine: 50, detune: 0, waveform: s.w, rate1: s.att.saturating_add(8).min(95), rate2: s.dec.saturating_add(10).min(95), rate3: s.dec.saturating_sub(4).max(24), rate4: s.rel.saturating_add(8).min(95), level1: 41, level2: 29, level3: 19, level4: 9, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP6 tower top (3x), feedback source
            OperatorPatch { freq_coarse: 3, freq_fine: 0, detune: 0, waveform: s.w, rate1: s.att.saturating_add(10).min(95), rate2: s.dec.saturating_add(12).min(95), rate3: s.dec.saturating_sub(2).max(22), rate4: s.rel.saturating_add(10).min(95), level1: 39, level2: 27, level3: 17, level4: 7, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
        ],
    }
}

/// Bell/percussion voice: algorithm 22 (UI 22: OP2→OP1, OP6→OP3+OP4+OP5),
/// fast decay to silence — chimes, glocks, xylophones, vibes, mallets.
#[allow(clippy::too_many_arguments)]
fn build_bell(name: &str, mod_c: u8, mod_f: u8, mod_l: u8, att: u8, dec: u8, rel: u8, kvs: u8, amd: u8, lfo_speed: u8, vol: u8) -> Patch {
    Patch {
        name: name.into(),
        group: "synth".into(),
        algorithm: 21, // UI 22
        feedback: 4,
        lfo_speed,
        lfo_delay: 0,
        lfo_amd: amd,
        lfo_pmd: 0,
        lfo_wave: 4,
        volume: vol,
        operators: [
            // OP1 carrier: strike tone
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: att, rate2: dec, rate3: dec.saturating_sub(30).max(20), rate4: rel, level1: 74, level2: 40, level3: 16, level4: 0, velocity: kvs, ams: if amd > 0 { 1 } else { 0 }, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP2 modulator: inharmonic strike
            OperatorPatch { freq_coarse: mod_c, freq_fine: mod_f, detune: 0, waveform: 1, rate1: att, rate2: dec.saturating_add(8).min(95), rate3: dec.saturating_sub(26).max(16), rate4: rel, level1: mod_l, level2: 34, level3: 12, level4: 0, velocity: kvs.saturating_add(1).min(7), ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP3 partial 2x
            OperatorPatch { freq_coarse: 2, freq_fine: 37, detune: 0, waveform: 1, rate1: att, rate2: dec.saturating_sub(12).max(20), rate3: dec.saturating_sub(34).max(16), rate4: rel, level1: 47, level2: 24, level3: 9, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP4 partial 3x
            OperatorPatch { freq_coarse: 3, freq_fine: 0, detune: 0, waveform: 1, rate1: att, rate2: dec.saturating_sub(20).max(18), rate3: dec.saturating_sub(40).max(14), rate4: rel, level1: 37, level2: 18, level3: 7, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP5 partial 1x, slightly flat: beating shimmer
            OperatorPatch { freq_coarse: 1, freq_fine: 41, detune: -2, waveform: 1, rate1: att, rate2: dec.saturating_sub(16).max(18), rate3: dec.saturating_sub(36).max(14), rate4: rel, level1: 33, level2: 16, level3: 6, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            // OP6 feedback modulator into OP3/OP4/OP5
            OperatorPatch { freq_coarse: 5, freq_fine: 0, detune: 0, waveform: 1, rate1: att, rate2: dec.saturating_add(4).min(95), rate3: dec.saturating_sub(30).max(14), rate4: rel, level1: 51, level2: 28, level3: 11, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
        ],
    }
}

fn synth_bank() -> Vec<Patch> {
    let mut bank: Vec<Patch> = vec![
        PRESETS[1].clone(), // BASS 1 (legacy)
        PRESETS[2].clone(), // POLY PAD (legacy)
        PRESETS[3].clone(), // BRASS 1 (legacy)
        PRESETS[4].clone(), // GLASS KEY (legacy)
        PRESETS[6].clone(), // BREAK FREE BRASS (legacy)
    ];
    // Sharp two-operator FM voices — the saw/square/pulse tables do the work.
    const FM2: [Fm2Spec; 6] = [
        Fm2Spec { name: "SAW LEAD", group: "synth", fb: 7, w: W_SAW, mod_fc: 1, mod_f: 0, mod_l: 66, att: 72, dec: 50, sus: 56, rel: 46, kvs: 6, pmd: 4, speed: 28, delay: 6, vol: 80 },
        Fm2Spec { name: "ACID SAW", group: "synth", fb: 7, w: W_SAW, mod_fc: 2, mod_f: 0, mod_l: 70, att: 80, dec: 55, sus: 50, rel: 50, kvs: 7, pmd: 0, speed: 24, delay: 0, vol: 80 },
        Fm2Spec { name: "SQUARE LEAD", group: "synth", fb: 6, w: W_SQUARE, mod_fc: 1, mod_f: 0, mod_l: 62, att: 70, dec: 48, sus: 55, rel: 44, kvs: 6, pmd: 5, speed: 30, delay: 8, vol: 78 },
        Fm2Spec { name: "PULSE LEAD", group: "synth", fb: 7, w: W_PULSE, mod_fc: 1, mod_f: 0, mod_l: 64, att: 72, dec: 50, sus: 54, rel: 46, kvs: 6, pmd: 6, speed: 26, delay: 10, vol: 78 },
        Fm2Spec { name: "SAW BASS", group: "synth", fb: 6, w: W_SAW, mod_fc: 1, mod_f: 0, mod_l: 60, att: 82, dec: 55, sus: 52, rel: 52, kvs: 7, pmd: 0, speed: 20, delay: 0, vol: 84 },
        Fm2Spec { name: "PULSE BASS", group: "synth", fb: 6, w: W_PULSE, mod_fc: 2, mod_f: 0, mod_l: 58, att: 84, dec: 52, sus: 50, rel: 50, kvs: 7, pmd: 0, speed: 20, delay: 0, vol: 82 },
    ];
    bank.extend(FM2.iter().map(build_fm2));
    // Supersaw walls: five detuned saw carriers per voice (UI 24).
    const SUPERSAWS: [SupersawSpec; 6] = [
        SupersawSpec { name: "SUPER SAW", ratios: [1, 1, 1, 1, 1], spread: 4, att: 70, dec: 48, sus: 56, rel: 44, pmd: 5, speed: 28, delay: 6, vol: 78 },
        SupersawSpec { name: "FAT SAW", ratios: [1, 1, 1, 2, 2], spread: 6, att: 68, dec: 46, sus: 55, rel: 42, pmd: 6, speed: 26, delay: 8, vol: 78 },
        SupersawSpec { name: "WIDE SAW", ratios: [1, 1, 1, 1, 1], spread: 7, att: 34, dec: 30, sus: 58, rel: 34, pmd: 8, speed: 26, delay: 16, vol: 74 },
        SupersawSpec { name: "SAW STACK", ratios: [1, 1, 2, 2, 1], spread: 3, att: 66, dec: 44, sus: 54, rel: 40, pmd: 4, speed: 30, delay: 4, vol: 78 },
        SupersawSpec { name: "SAW STRINGS", ratios: [1, 1, 1, 1, 1], spread: 5, att: 32, dec: 28, sus: 60, rel: 32, pmd: 7, speed: 28, delay: 14, vol: 74 },
        SupersawSpec { name: "SAW WINDS", ratios: [1, 1, 1, 1, 2], spread: 6, att: 36, dec: 30, sus: 60, rel: 40, pmd: 9, speed: 26, delay: 20, vol: 74 },
    ];
    bank.extend(SUPERSAWS.iter().map(build_supersaw));
    // Sharp FM-tower brass.
    bank.push(build_tower(&TowerSpec {
        name: "SAW BRASS", group: "synth", w: W_SAW, fb: 5, bright: 62,
        att: 66, dec: 48, rel: 44, pmd: 5, speed: 26, delay: 8, vol: 80,
    }));
    // Mallets and bells (algorithm 22).
    bank.push(build_bell("CHIME BELLS", 14, 0, 60, 82, 60, 55, 6, 0, 30, 76));
    bank.push(build_bell("TUBULAR", 7, 0, 64, 80, 66, 58, 6, 0, 30, 76));
    bank.push(build_bell("GLOCKENSPIEL", 14, 50, 58, 88, 52, 50, 7, 0, 30, 74));
    bank.push(build_bell("XYLOPHONE", 9, 0, 62, 90, 44, 46, 7, 0, 30, 74));
    bank.push(build_bell("VIBRAPHONE", 5, 0, 56, 80, 58, 54, 6, 16, 40, 74));
    // Sine pads (algorithm 19).
    let pad = |name: &str, att: u8, bright: u8, pmd: u8, delay: u8, det: i8, vol: u8| Patch {
        name: name.into(),
        group: "synth".into(),
        algorithm: 18, // UI 19
        feedback: 2,
        lfo_speed: 26,
        lfo_delay: delay,
        lfo_amd: 0,
        lfo_pmd: pmd,
        lfo_wave: 4,
        volume: vol,
        operators: [
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: att, rate2: 30, rate3: 25, rate4: 30, level1: 72, level2: 57, level3: 42, level4: 26, velocity: 2, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: det, waveform: 1, rate1: att, rate2: 30, rate3: 25, rate4: 30, level1: bright, level2: 36, level3: 24, level4: 12, velocity: 0, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 50, detune: -det, waveform: 1, rate1: att, rate2: 32, rate3: 26, rate4: 32, level1: 44, level2: 28, level3: 18, level4: 8, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: -det, waveform: 1, rate1: att, rate2: 32, rate3: 26, rate4: 32, level1: 52, level2: 38, level3: 26, level4: 13, velocity: 0, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: det + 1, waveform: 1, rate1: att, rate2: 32, rate3: 26, rate4: 32, level1: 49, level2: 36, level3: 24, level4: 12, velocity: 0, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 4, freq_fine: 0, detune: 0, waveform: 1, rate1: att, rate2: 32, rate3: 26, rate4: 32, level1: 47, level2: 33, level3: 22, level4: 10, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
        ],
    };
    bank.push(pad("WARM PAD", 34, 48, 5, 20, 3, 70));
    bank.push(pad("SPACE PAD", 30, 50, 14, 30, 4, 70));
    bank.push(Patch {
        name: "BRASS STAB".into(),
        group: "synth".into(),
        algorithm: 21, // UI 22
        feedback: 5,
        lfo_speed: 24,
        lfo_delay: 20,
        lfo_amd: 0,
        lfo_pmd: 4,
        lfo_wave: 4,
        volume: 76,
        operators: [
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: 82, rate2: 50, rate3: 40, rate4: 46, level1: 78, level2: 60, level3: 52, level4: 0, velocity: 6, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: 1, rate1: 84, rate2: 52, rate3: 42, rate4: 48, level1: 64, level2: 50, level3: 44, level4: 0, velocity: 7, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: 1, rate1: 78, rate2: 48, rate3: 38, rate4: 44, level1: 56, level2: 44, level3: 38, level4: 0, velocity: 3, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 3, freq_fine: 0, detune: 0, waveform: 1, rate1: 76, rate2: 46, rate3: 36, rate4: 42, level1: 46, level2: 40, level3: 34, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: -3, waveform: 1, rate1: 82, rate2: 50, rate3: 40, rate4: 46, level1: 50, level2: 42, level3: 36, level4: 0, velocity: 4, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, rate1: 82, rate2: 50, rate3: 40, rate4: 46, level1: 60, level2: 48, level3: 42, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0 },
        ],
    });
    bank
}

// ───────────────────────────────────────────────────────────── bank ─────

/// The full 128-instrument factory bank, grouped: piano, e.piano, organ,
/// strings, synth. Each group starts with its classic hand-crafted preset.
pub fn factory_bank() -> Vec<Patch> {
    let mut bank = Vec::with_capacity(128);
    bank.extend(piano_bank());
    bank.extend(epiano_bank());
    bank.extend(organ_bank());
    bank.extend(strings_bank());
    bank.extend(synth_bank());
    bank
}

/// Load the instrument bank from a directory of JSON patch files, ordered by
/// file name (`NNN_NAME.json` keeps the bank order stable). Invalid or
/// unreadable files are skipped with a warning; an empty/missing directory
/// yields an empty bank (the caller falls back to [`factory_bank`]).
pub fn load_bank(dir: &Path) -> Vec<Patch> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect(),
        Err(_) => return Vec::new(),
    };
    files.sort();
    let mut bank = Vec::new();
    for f in files {
        match std::fs::read_to_string(&f) {
            Ok(json) => match serde_json::from_str::<Patch>(&json) {
                Ok(mut p) => {
                    p.sanitize();
                    bank.push(p);
                }
                Err(e) => eprintln!("synth2: skipping {}: bad patch ({e})", f.display()),
            },
            Err(e) => eprintln!("synth2: skipping {}: cannot read ({e})", f.display()),
        }
    }
    bank
}

/// Write the bank as one JSON file per instrument (`NNN_NAME.json`), so
/// every definition is an external, editable file. Returns the file count.
pub fn write_bank(dir: &Path, bank: &[Patch]) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut written = 0;
    for (i, p) in bank.iter().enumerate() {
        let file = dir.join(format!("{:03}_{}.json", i, sanitize_name(&p.name)));
        let json = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
        std::fs::write(&file, json).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use std::collections::HashSet;

    #[test]
    fn factory_bank_has_128_instruments() {
        let bank = factory_bank();
        assert_eq!(bank.len(), 128, "factory bank must cover the full MIDI PC range");
    }

    #[test]
    fn every_group_is_covered() {
        let bank = factory_bank();
        for g in GROUPS {
            let n = bank.iter().filter(|p| p.group == g).count();
            assert!(n >= 20, "group {g} has only {n} instruments");
        }
        // Every instrument belongs to a known group.
        for p in &bank {
            assert!(group_index(&p.group).is_some(), "{}: unknown group {:?}", p.name, p.group);
        }
    }

    #[test]
    fn names_are_unique() {
        let bank = factory_bank();
        let mut seen = HashSet::new();
        for p in &bank {
            assert!(seen.insert(p.name.clone()), "duplicate instrument name: {}", p.name);
        }
    }

    #[test]
    fn legacy_presets_remain_in_the_bank() {
        let bank = factory_bank();
        for legacy in PRESETS.iter() {
            let found = bank
                .iter()
                .find(|p| p.name == legacy.name)
                .unwrap_or_else(|| panic!("legacy preset {} missing from bank", legacy.name));
            assert_eq!(found.group, legacy.group, "{}: group changed", legacy.name);
        }
    }

    #[test]
    fn bank_is_sanitize_stable() {
        for p in factory_bank() {
            let mut q = p.clone();
            q.sanitize();
            assert_eq!(p, q, "{}: builder produced out-of-range values", p.name);
        }
    }

    #[test]
    fn write_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("synth2-bank-rt-{}", std::process::id()));
        let bank = factory_bank();
        let n = write_bank(&dir, &bank).expect("write_bank");
        assert_eq!(n, 128);
        let loaded = load_bank(&dir);
        assert_eq!(loaded, bank, "roundtrip must preserve order and content");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_bank_tolerates_missing_and_junk() {
        let dir = std::env::temp_dir().join(format!("synth2-bank-junk-{}", std::process::id()));
        // Missing directory: empty bank, no panic.
        assert!(load_bank(&dir.join("nope")).is_empty());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("000_bad.json"), "{ not json").unwrap();
        std::fs::write(dir.join("001_notjson.txt"), "ignored").unwrap();
        let mut ok = factory_bank()[0].clone();
        ok.name = "OK ONE".into();
        std::fs::write(
            dir.join("002_ok.json"),
            serde_json::to_string(&ok).unwrap(),
        )
        .unwrap();
        let loaded = load_bank(&dir);
        assert_eq!(loaded.len(), 1, "only the valid patch loads");
        assert_eq!(loaded[0].name, "OK ONE");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Every bank instrument must actually sound: render a short chord and
    /// require an audible peak. Catches silent or near-silent recipes.
    #[test]
    fn every_instrument_renders_audible() {
        let rate = 44100.0f32;
        let frames = (0.3 * rate) as usize;
        for p in factory_bank() {
            let mut eng = Engine::new(p.clone());
            for n in [60u8, 64, 67] {
                eng.note_on(n, 100);
            }
            let mut buf = vec![0.0f32; frames * 2];
            eng.render(&mut buf, rate);
            let peak = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
            assert!(peak > 0.002, "{}: renders silent (peak {peak:.5})", p.name);
            for n in [60u8, 64, 67] {
                eng.note_off(n);
            }
        }
    }
}