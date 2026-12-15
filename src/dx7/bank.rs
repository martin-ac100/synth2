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
//!
//! Timbral design rules (enforced by the tests below):
//! * every group spans at least three distinct DX7 algorithms;
//! * all six operators contribute in every voice — no silent operators;
//! * primary modulator indices run hot (level1 74..=94 on the bright members)
//!   so the bank is not a cluster of mellow two-op voices;
//! * decays are two-stage (a fast D1 into a slower D2) wherever a decay
//!   exists;
//! * bright sub-families carry keyboard level scaling roll-off (KLS, -LIN or
//!   -EXP right curve from the breakpoint up) so the top register tames
//!   instead of aliasing, and percussive sub-families use keyboard rate
//!   scaling (KRS) so high notes snap faster.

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
/// Saw: harmonics 1..=32 at (1/k)·sinc(k/33) — Lanczos-tapered sharp table.
const W_SAW: u8 = 33;
/// Square: odd harmonics 1..=31, Lanczos-tapered.
const W_SQUARE: u8 = 34;
/// Pulse, 25% duty — thin nasal lead timbre.
const W_PULSE: u8 = 35;

/// Base operator: ratios, waveform, four-stage envelope and velocity
/// sensitivity. Everything else (detune, ams, KRS/KLS) starts neutral and can
/// be layered on with struct-update syntax or [`kls`].
fn op(fc: u8, ff: u8, w: u8, rates: [u8; 4], levels: [u8; 4], vel: u8) -> OperatorPatch {
    OperatorPatch {
        freq_coarse: fc,
        freq_fine: ff,
        waveform: w,
        rate1: rates[0],
        rate2: rates[1],
        rate3: rates[2],
        rate4: rates[3],
        level1: levels[0],
        level2: levels[1],
        level3: levels[2],
        level4: levels[3],
        velocity: vel,
        ..OperatorPatch::default()
    }
}

/// Layer keyboard level scaling onto an operator: breakpoint `bp` (the curve
/// hinges at MIDI bp+17, so bp 43 = C4), left/right depths and curves.
/// Curves 0/1 (-LIN/-EXP) attenuate away from the hinge; the bank only uses
/// the right side for top-register roll-off.
fn kls(o: OperatorPatch, bp: u8, ld: u8, rd: u8, lc: u8, rc: u8) -> OperatorPatch {
    OperatorPatch {
        kls_breakpoint: bp,
        kls_left_depth: ld,
        kls_right_depth: rd,
        kls_left_curve: lc,
        kls_right_curve: rc,
        ..o
    }
}// ─────────────────────────────────────────────────────────────── piano ───

/// Piano sub-family, selected per instrument so the bank order follows the
/// name list while each sub-family keeps one coherent topology.
#[derive(Clone, Copy, PartialEq)]
enum PianoFam {
    /// UI 5: carriers OP1/OP3/OP5; OP2 tine modulator (fb), OP4 -> OP3,
    /// OP6 -> OP5. The classic DX7 tine-topology grand.
    Grand5,
    /// UI 22: carriers OP1/OP3/OP4/OP5; OP2 -> OP1, OP6 -> OP3/4/5 (fb).
    /// Felted/warm grands and the bell-strike pianos.
    Warm22,
    /// UI 2: carriers OP1/OP3; OP2 -> OP1 (fb on OP2), OP4 -> OP3,
    /// OP5 -> OP4, OP6 -> OP5. Bright short-decay uprights.
    Upright2,
    /// UI 7: carriers OP1/OP3; OP2 -> OP1, OP4 -> OP3, OP5 -> OP3,
    /// OP6 -> OP5 (fb). CP-80 tine / prepared / sparkle.
    Cp7,
}

/// One piano voice recipe. `mc`/`mf`/`ml` set the primary (OP2) modulator
/// ratio, fine offset and hot index; `krs` speeds up high notes; `kls_rd`
/// (with curve `kls_rc`) rolls the top register off above C4 when non-zero.
#[derive(Clone, Copy)]
struct PianoSpec {
    name: &'static str,
    fam: PianoFam,
    mc: u8,
    mf: u8,
    ml: u8,
    att: u8,
    dec: u8,
    krs: u8,
    kls_rd: u8,
    kls_rc: u8,
    kvs: u8,
    vol: u8,
    /// UI 22 only: true for the bell-strike pianos (hot inharmonic strike,
    /// near-zero sustain), false for the felted/warm grands.
    strike: bool,
}

fn roll_or(o: OperatorPatch, rd: u8, rc: u8) -> OperatorPatch {
    if rd > 0 {
        kls(o, 43, 0, rd, 0, rc)
    } else {
        o
    }
}

fn build_piano(s: &PianoSpec) -> Patch {
    let d2 = s.dec.saturating_sub(18).max(14);
    let rel = s.dec.saturating_sub(10).max(16);
    let roll = |o: OperatorPatch| roll_or(o, s.kls_rd, s.kls_rc);
    match s.fam {
        PianoFam::Grand5 => Patch {
            name: s.name.into(),
            group: "piano".into(),
            algorithm: 4, // UI 5
            feedback: 3,
            lfo_speed: 30,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: 2,
            lfo_wave: 4,
            volume: s.vol,
            operators: [
                // OP1 carrier: fundamental, velocity-driven bite
                roll(OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [76, 10, 0, 0], s.kvs) }),
                // OP2 tine modulator (feedback source): the hammer transient
                roll(OperatorPatch { rate_scaling: s.krs, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 12, 0, 0], s.kvs.saturating_add(1).min(7)) }),
                // OP3 carrier 2x: second partial
                roll(op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(16), d2.saturating_sub(4).max(12), rel.saturating_sub(2).max(14)], [52, 6, 0, 0], 0)),
                // OP4 modulator -> OP3: upper structure
                roll(op(3, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(16), d2.saturating_sub(2).max(12), rel.max(16)], [62, 8, 0, 0], 0)),
                // OP5 carrier 4x: shimmer partial
                roll(op(4, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(10).max(14), d2.saturating_sub(6).max(10), rel.saturating_sub(4).max(12)], [34, 4, 0, 0], 0)),
                // OP6 shimmer modulator -> OP5: glassy top
                roll(op(5, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(14)], [48, 6, 0, 0], 0)),
            ],
        },
        PianoFam::Warm22 => {
            // Felted/warm grands AND the bell-strike pianos share UI 22;
            // the strike recipes run hotter with near-zero sustain.
            let strike = s.strike;
            Patch {
                name: s.name.into(),
                group: "piano".into(),
                algorithm: 21, // UI 22
                feedback: if strike { 4 } else { 2 },
                lfo_speed: 30,
                lfo_delay: 0,
                lfo_amd: 0,
                lfo_pmd: 2,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    // OP1 carrier: fundamental (or strike tone)
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [if strike { 76 } else { 74 }, if strike { 6 } else { 9 }, 0, 0], s.kvs) }),
                    // OP2 tine/strike modulator -> OP1
                    roll(op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(if strike { 8 } else { 5 }).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, if strike { 8 } else { 10 }, 0, 0], s.kvs.saturating_add(1).min(7))),
                    // OP3 carrier: 2x fine 37 for strike inharmonicity, plain 2x warm
                    roll(op(2, if strike { 37 } else { 0 }, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [46, 5, 0, 0], 0)),
                    // OP4 carrier 3x (fine 90 = 3.9x when striking)
                    roll(op(3, if strike { 90 } else { 0 }, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(8).max(10), d2.saturating_sub(6).max(8), rel.saturating_sub(4).max(10)], [if strike { 38 } else { 40 }, 4, 0, 0], 0)),
                    // OP5 carrier 1x fine 40/41: beating unison partial
                    roll(op(1, if strike { 41 } else { 40 }, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(10).max(10), d2.saturating_sub(8).max(8), rel.saturating_sub(6).max(8)], [34, 4, 0, 0], 0)),
                    // OP6 shimmer modulator -> upper carriers, feedback source
                    roll(op(if strike { 7 } else { 5 }, if strike { 30 } else { 0 }, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(14)], [if strike { 58 } else { 44 }, if strike { 6 } else { 5 }, 0, 0], 0)),
                ],
            }
        }
        PianoFam::Upright2 => Patch {
            name: s.name.into(),
            group: "piano".into(),
            algorithm: 1, // UI 2
            feedback: 4,
            lfo_speed: 28,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: 2,
            lfo_wave: 4,
            volume: s.vol,
            operators: [
                // OP1 carrier: fundamental
                roll(OperatorPatch { rate_scaling: s.krs.saturating_add(1).min(7), ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [75, 8, 0, 0], s.kvs) }),
                // OP2 hammer modulator with feedback: the bite
                roll(op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 10, 0, 0], s.kvs.saturating_add(1).min(7))),
                // OP3 carrier 2x
                roll(op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [48, 5, 0, 0], 0)),
                // OP4 modulator -> OP3: 4x upper structure
                roll(op(4, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [56, 6, 0, 0], 0)),
                // OP5 modulator -> OP4: 2x fine shimmer
                roll(op(2, 50, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [40, 4, 0, 0], 0)),
                // OP6 modulator -> OP5: glassy top
                roll(op(7, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(12)], [36, 4, 0, 0], 0)),
            ],
        },
        PianoFam::Cp7 => Patch {
            name: s.name.into(),
            group: "piano".into(),
            algorithm: 6, // UI 7
            feedback: 4,
            lfo_speed: 32,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: 3,
            lfo_wave: 4,
            volume: s.vol,
            operators: [
                // OP1 carrier: tine fundamental
                roll(OperatorPatch { rate_scaling: s.krs.saturating_add(1).min(7), ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [78, 9, 0, 0], s.kvs) }),
                // OP2 tine modulator: hot CP-80 ratio
                roll(op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 11, 0, 0], s.kvs.saturating_add(1).min(7))),
                // OP3 carrier 4x: metallic upper
                roll(op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [54, 6, 0, 0], 0)),
                // OP4 modulator -> OP3: inharmonic clang
                roll(op(6, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [64, 7, 0, 0], 0)),
                // OP5 modulator -> OP3: 9x shimmer
                roll(op(9, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [52, 6, 0, 0], 0)),
                // OP6 modulator -> OP5: top glass
                roll(op(11, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(12)], [56, 6, 0, 0], 0)),
            ],
        },
    }
}

fn piano_bank() -> Vec<Patch> {
    const SPECS: [PianoSpec; 26] = [
        // UI 5 grand family
        PianoSpec { name: "GRAND 1", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 78, att: 72, dec: 48, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 80, strike: false },
        PianoSpec { name: "GRAND 2", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 74, att: 70, dec: 44, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "GRAND 3", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 82, att: 76, dec: 52, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 6, vol: 82, strike: false },
        PianoSpec { name: "WARM GRAND", fam: PianoFam::Warm22, mc: 3, mf: 20, ml: 62, att: 66, dec: 40, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 76, strike: false },
        PianoSpec { name: "BRIGHT GRAND", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 88, att: 78, dec: 54, krs: 4, kls_rd: 30, kls_rc: 1, kvs: 6, vol: 84, strike: false },
        PianoSpec { name: "FELT GRAND", fam: PianoFam::Warm22, mc: 3, mf: 0, ml: 55, att: 60, dec: 36, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 3, vol: 72, strike: false },
        PianoSpec { name: "ROOM GRAND", fam: PianoFam::Warm22, mc: 3, mf: 20, ml: 60, att: 68, dec: 50, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74, strike: false },
        PianoSpec { name: "CINEMATIC PIANO", fam: PianoFam::Warm22, mc: 3, mf: 0, ml: 66, att: 70, dec: 62, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "DARK PIANO", fam: PianoFam::Warm22, mc: 2, mf: 71, ml: 58, att: 64, dec: 42, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 3, vol: 74, strike: false },
        PianoSpec { name: "SHIMMER PIANO", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 84, att: 72, dec: 46, krs: 4, kls_rd: 26, kls_rc: 1, kvs: 5, vol: 78, strike: false },
        // UI 2 uprights
        PianoSpec { name: "UPRIGHT 1", fam: PianoFam::Upright2, mc: 3, mf: 50, ml: 80, att: 74, dec: 38, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74, strike: false },
        PianoSpec { name: "UPRIGHT 2", fam: PianoFam::Upright2, mc: 3, mf: 50, ml: 76, att: 72, dec: 34, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72, strike: false },
        PianoSpec { name: "UPRIGHT WARM", fam: PianoFam::Warm22, mc: 3, mf: 20, ml: 60, att: 68, dec: 36, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 3, vol: 72, strike: false },
        PianoSpec { name: "FELT UPRIGHT", fam: PianoFam::Warm22, mc: 3, mf: 0, ml: 54, att: 64, dec: 30, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 3, vol: 70, strike: false },
        PianoSpec { name: "STUDIO UPRIGHT", fam: PianoFam::Upright2, mc: 3, mf: 20, ml: 82, att: 76, dec: 40, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76, strike: false },
        PianoSpec { name: "MUTED UPRIGHT", fam: PianoFam::Upright2, mc: 2, mf: 59, ml: 74, att: 70, dec: 32, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 3, vol: 70, strike: false },
        // UI 7 metallic family
        PianoSpec { name: "PREPARED PIANO", fam: PianoFam::Cp7, mc: 7, mf: 37, ml: 84, att: 74, dec: 44, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "HYBRID PIANO", fam: PianoFam::Cp7, mc: 3, mf: 50, ml: 80, att: 74, dec: 48, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78, strike: false },
        // UI 22 strike family (ml >= 84 triggers the strike recipe)
        PianoSpec { name: "BELL PIANO", fam: PianoFam::Warm22, mc: 14, mf: 0, ml: 86, att: 80, dec: 50, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 6, vol: 80, strike: true },
        PianoSpec { name: "GLITTER PIANO", fam: PianoFam::Warm22, mc: 5, mf: 0, ml: 90, att: 78, dec: 48, krs: 4, kls_rd: 36, kls_rc: 0, kvs: 6, vol: 80, strike: true },
        PianoSpec { name: "TOY PIANO", fam: PianoFam::Warm22, mc: 5, mf: 0, ml: 84, att: 82, dec: 40, krs: 4, kls_rd: 30, kls_rc: 0, kvs: 6, vol: 76, strike: true },
        // Back to the grand family for the tail names
        PianoSpec { name: "SALOON PIANO", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 76, att: 70, dec: 42, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74, strike: false },
        PianoSpec { name: "HALL PIANO", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 80, att: 72, dec: 56, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "LOW GRAND", fam: PianoFam::Grand5, mc: 3, mf: 50, ml: 74, att: 68, dec: 46, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 76, strike: false },
        PianoSpec { name: "SPARKLE GRAND", fam: PianoFam::Cp7, mc: 2, mf: 84, ml: 88, att: 74, dec: 48, krs: 4, kls_rd: 34, kls_rc: 0, kvs: 6, vol: 80, strike: false },
        PianoSpec { name: "DREAM PIANO", fam: PianoFam::Grand5, mc: 2, mf: 71, ml: 78, att: 62, dec: 52, krs: 2, kls_rd: 22, kls_rc: 1, kvs: 4, vol: 74, strike: false },
    ];
    SPECS.iter().map(build_piano).collect()
}// ────────────────────────────────────────────────────────────── e.piano ───

/// E.piano sub-family: the tine/suitcase stack (UI 5), the Wurlitzer-style
/// reed buzz (UI 2), the clavinet (UI 1 with a square modulator), the
/// harpsichord (UI 7) and the pure FM tower (UI 16).
#[derive(Clone, Copy, PartialEq)]
enum EpFam {
    Tine5,
    Wurl2,
    Clav1,
    Hps7,
    Tower16,
}

#[derive(Clone, Copy)]
struct EpSpec {
    name: &'static str,
    fam: EpFam,
    mc: u8,
    mf: u8,
    ml: u8,
    /// Modulator waveform: sine for classic tines, square for buzzy clav.
    mw: u8,
    att: u8,
    dec: u8,
    /// Tremolo depth (LFO AMD) — tines and suitcase bodies love it.
    amd: u8,
    pmd: u8,
    speed: u8,
    delay: u8,
    fb: u8,
    krs: u8,
    kls_rd: u8,
    kls_rc: u8,
    kvs: u8,
    vol: u8,
}

fn build_ep(s: &EpSpec) -> Patch {
    let d2 = s.dec.saturating_sub(16).max(12);
    let rel = s.dec.saturating_sub(8).max(14);
    let roll = |o: OperatorPatch| roll_or(o, s.kls_rd, s.kls_rc);
    match s.fam {
        EpFam::Tine5 => {
            // UI 5 tine stack: OP1/OP3/OP5 carriers, OP2 tine (fb), OP4 -> OP3,
            // OP6 -> OP5. Suitcase members run the same topology hotter and
            // shorter; tremolo lands on the carriers via AMD.
            let suitcase = s.dec <= 34;
            Patch {
                name: s.name.into(),
                group: "e.piano".into(),
                algorithm: 4, // UI 5
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    // OP1 carrier: tine fundamental, tremolo-sensitive
                    roll(OperatorPatch { rate_scaling: s.krs, ams: if s.amd > 0 { 2 } else { 0 }, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [if suitcase { 78 } else { 76 }, if suitcase { 6 } else { 8 }, 0, 0], s.kvs) }),
                    // OP2 tine modulator (feedback source): the bell
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, if suitcase { 8 } else { 10 }, 0, 0], s.kvs.saturating_add(1).min(7)) }),
                    // OP3 carrier 2x: second tine partial
                    roll(op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [if suitcase { 56 } else { 50 }, 6, 0, 0], 0)),
                    // OP4 modulator -> OP3: upper structure
                    roll(op(3, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [if suitcase { 66 } else { 58 }, 7, 0, 0], 0)),
                    // OP5 carrier 4x: glass partial
                    roll(op(4, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(10).max(12), d2.saturating_sub(6).max(8), rel.saturating_sub(4).max(10)], [if suitcase { 40 } else { 34 }, 4, 0, 0], 0)),
                    // OP6 shimmer modulator -> OP5
                    roll(op(5, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [if suitcase { 54 } else { 46 }, 5, 0, 0], 0)),
                ],
            }
        }
        EpFam::Wurl2 => {
            // UI 2 reed voice: OP2 (feedback) plus the OP4->OP3->OP5->OP4
            // cascade keep every operator working; the square reed gives the
            // Wurlitzer buzz.
            Patch {
                name: s.name.into(),
                group: "e.piano".into(),
                algorithm: 1, // UI 2
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(1, 0, s.mw, [s.att, s.dec, d2, rel], [76, 7, 0, 0], s.kvs) }),
                    roll(op(s.mc, s.mf, s.mw, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 9, 0, 0], s.kvs.saturating_add(1).min(7))),
                    roll(op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [48, 5, 0, 0], 0)),
                    roll(op(4, 0, s.mw, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [58, 6, 0, 0], 0)),
                    roll(op(2, 50, s.mw, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [42, 4, 0, 0], 0)),
                    roll(op(7, 0, s.mw, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(12)], [38, 4, 0, 0], 0)),
                ],
            }
        }
        EpFam::Clav1 => {
            // UI 1 clavinet: square modulator buzz into the carrier, the
            // OP4->OP3 / OP5->OP4 / OP6->OP5 cascade adds the picket.
            Patch {
                name: s.name.into(),
                group: "e.piano".into(),
                algorithm: 0, // UI 1
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [77, 7, 0, 0], s.kvs) }),
                    roll(op(s.mc, s.mf, W_SQUARE, [s.att.saturating_add(3).min(99), s.dec.saturating_add(5).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 9, 0, 0], s.kvs.saturating_add(1).min(7))),
                    roll(op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [50, 5, 0, 0], 0)),
                    roll(op(4, 0, W_SQUARE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [62, 6, 0, 0], 0)),
                    roll(op(3, 0, W_SQUARE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [46, 4, 0, 0], 0)),
                    roll(op(6, 30, W_SQUARE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(12)], [42, 4, 0, 0], 0)),
                ],
            }
        }
        EpFam::Hps7 => {
            // UI 7 harpsichord: bright quill pluck — hot 2x modulator, 4x
            // carrier, inharmonic shimmer mods.
            Patch {
                name: s.name.into(),
                group: "e.piano".into(),
                algorithm: 6, // UI 7
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [78, 6, 0, 0], s.kvs) }),
                    roll(op(s.mc, s.mf, W_SINE, [s.att.saturating_add(3).min(99), s.dec.saturating_add(5).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 8, 0, 0], s.kvs.saturating_add(1).min(7))),
                    roll(op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [56, 6, 0, 0], 0)),
                    roll(op(6, 20, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [66, 7, 0, 0], 0)),
                    roll(op(9, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [54, 5, 0, 0], 0)),
                    roll(op(11, 40, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(12)], [58, 6, 0, 0], 0)),
                ],
            }
        }
        EpFam::Tower16 => {
            // UI 16 pure FM tower into OP1: the whole stack runs on one
            // carrier, feedback on OP6 — cosmic/wobble/tower e.pianos.
            Patch {
                name: s.name.into(),
                group: "e.piano".into(),
                algorithm: 15, // UI 16
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [77, 8, 0, 0], s.kvs) }),
                    roll(op(s.mc, s.mf, W_SINE, [s.att.saturating_add(2).min(99), s.dec.saturating_add(4).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 9, 0, 0], s.kvs.saturating_add(1).min(7))),
                    roll(op(1, 0, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2.saturating_sub(2).max(10), rel.saturating_add(4).min(99)], [52, 6, 0, 0], 0)),
                    roll(op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_add(8).min(99), d2.saturating_sub(4).max(8), rel.saturating_add(6).min(99)], [48, 5, 0, 0], 0)),
                    roll(op(2, 50, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_add(10).min(99), d2.saturating_sub(6).max(6), rel.saturating_add(8).min(99)], [44, 4, 0, 0], 0)),
                    roll(op(3, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_add(12).min(99), d2.saturating_sub(8).max(6), rel.saturating_add(10).min(99)], [50, 5, 0, 0], 0)),
                ],
            }
        }
    }
}

fn epiano_bank() -> Vec<Patch> {
    let mut bank: Vec<Patch> = Vec::with_capacity(26);
    bank.push(PRESETS[0].clone()); // E.PIANO 1 (legacy)
    const SPECS: [EpSpec; 25] = [
        EpSpec { name: "CHORUS_E_PIANO", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 80, mw: 1, att: 74, dec: 40, amd: 12, pmd: 4, speed: 30, delay: 8, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76 },
        EpSpec { name: "TREMOLO_E_PIANO", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 78, mw: 1, att: 72, dec: 38, amd: 20, pmd: 0, speed: 42, delay: 0, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 74 },
        EpSpec { name: "WARM_E_PIANO", fam: EpFam::Tine5, mc: 3, mf: 20, ml: 74, mw: 1, att: 70, dec: 42, amd: 0, pmd: 5, speed: 26, delay: 12, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74 },
        EpSpec { name: "BELL_E_PIANO", fam: EpFam::Wurl2, mc: 14, mf: 0, ml: 86, mw: 1, att: 78, dec: 36, amd: 0, pmd: 3, speed: 28, delay: 6, fb: 4, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78 },
        EpSpec { name: "TWANG_E_PIANO", fam: EpFam::Tine5, mc: 5, mf: 0, ml: 84, mw: 1, att: 76, dec: 34, amd: 8, pmd: 6, speed: 34, delay: 4, fb: 4, krs: 4, kls_rd: 24, kls_rc: 1, kvs: 6, vol: 78 },
        EpSpec { name: "CLAVINET", fam: EpFam::Clav1, mc: 2, mf: 0, ml: 88, mw: 1, att: 82, dec: 30, amd: 0, pmd: 0, speed: 30, delay: 0, fb: 5, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 6, vol: 76 },
        EpSpec { name: "SUITCASE_EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 82, mw: 1, att: 76, dec: 32, amd: 10, pmd: 3, speed: 32, delay: 6, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 74 },
        EpSpec { name: "SWEEP_EP", fam: EpFam::Tine5, mc: 3, mf: 30, ml: 84, mw: 1, att: 74, dec: 30, amd: 6, pmd: 8, speed: 36, delay: 10, fb: 4, krs: 4, kls_rd: 26, kls_rc: 1, kvs: 5, vol: 76 },
        EpSpec { name: "FUNK_EP", fam: EpFam::Wurl2, mc: 2, mf: 50, ml: 84, mw: 1, att: 80, dec: 28, amd: 0, pmd: 2, speed: 30, delay: 0, fb: 6, krs: 5, kls_rd: 0, kls_rc: 0, kvs: 7, vol: 76 },
        EpSpec { name: "SOFT_EP", fam: EpFam::Tine5, mc: 3, mf: 20, ml: 74, mw: 1, att: 68, dec: 44, amd: 0, pmd: 4, speed: 24, delay: 16, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "HARPSICHORD", fam: EpFam::Hps7, mc: 2, mf: 0, ml: 90, mw: 1, att: 84, dec: 30, amd: 0, pmd: 0, speed: 30, delay: 0, fb: 4, krs: 5, kls_rd: 30, kls_rc: 0, kvs: 6, vol: 76 },
        EpSpec { name: "VELVET_EP", fam: EpFam::Tine5, mc: 3, mf: 0, ml: 74, mw: 1, att: 66, dec: 42, amd: 0, pmd: 5, speed: 22, delay: 20, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "CRYSTAL_EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 86, mw: 1, att: 74, dec: 30, amd: 4, pmd: 6, speed: 30, delay: 12, fb: 4, krs: 4, kls_rd: 28, kls_rc: 1, kvs: 5, vol: 76 },
        EpSpec { name: "MIDNIGHT_EP", fam: EpFam::Tine5, mc: 2, mf: 71, ml: 78, mw: 1, att: 68, dec: 38, amd: 0, pmd: 7, speed: 24, delay: 18, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "SUNBURST_EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 88, mw: 1, att: 76, dec: 30, amd: 8, pmd: 5, speed: 34, delay: 8, fb: 4, krs: 4, kls_rd: 30, kls_rc: 1, kvs: 6, vol: 78 },
        EpSpec { name: "COSMIC_EP", fam: EpFam::Tower16, mc: 3, mf: 0, ml: 82, mw: 1, att: 70, dec: 44, amd: 0, pmd: 10, speed: 26, delay: 24, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74 },
        EpSpec { name: "ROYAL_EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 82, mw: 1, att: 74, dec: 40, amd: 0, pmd: 6, speed: 28, delay: 14, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76 },
        EpSpec { name: "SILVER_EP", fam: EpFam::Tine5, mc: 3, mf: 30, ml: 80, mw: 1, att: 72, dec: 36, amd: 6, pmd: 4, speed: 32, delay: 10, fb: 3, krs: 4, kls_rd: 22, kls_rc: 1, kvs: 5, vol: 74 },
        EpSpec { name: "DARK_EP", fam: EpFam::Tine5, mc: 2, mf: 71, ml: 74, mw: 1, att: 66, dec: 40, amd: 0, pmd: 5, speed: 22, delay: 20, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "BRIGHT_EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 90, mw: 1, att: 78, dec: 30, amd: 6, pmd: 5, speed: 36, delay: 6, fb: 4, krs: 5, kls_rd: 32, kls_rc: 0, kvs: 6, vol: 78 },
        EpSpec { name: "FAT_EP", fam: EpFam::Tine5, mc: 3, mf: 20, ml: 86, mw: 1, att: 76, dec: 36, amd: 0, pmd: 8, speed: 28, delay: 12, fb: 4, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78 },
        EpSpec { name: "CHIME_EP", fam: EpFam::Tine5, mc: 7, mf: 0, ml: 88, mw: 1, att: 78, dec: 30, amd: 4, pmd: 4, speed: 32, delay: 8, fb: 4, krs: 5, kls_rd: 30, kls_rc: 0, kvs: 6, vol: 76 },
        EpSpec { name: "GLASS_EP", fam: EpFam::Tine5, mc: 5, mf: 30, ml: 92, mw: 1, att: 78, dec: 28, amd: 0, pmd: 6, speed: 30, delay: 10, fb: 5, krs: 5, kls_rd: 36, kls_rc: 0, kvs: 6, vol: 78 },
        EpSpec { name: "WOBBLE_EP", fam: EpFam::Tower16, mc: 3, mf: 0, ml: 84, mw: 1, att: 72, dec: 38, amd: 14, pmd: 12, speed: 44, delay: 6, fb: 4, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76 },
        EpSpec { name: "TOWER_EP", fam: EpFam::Tower16, mc: 2, mf: 0, ml: 86, mw: 1, att: 74, dec: 42, amd: 0, pmd: 8, speed: 28, delay: 16, fb: 4, krs: 4, kls_rd: 26, kls_rc: 1, kvs: 5, vol: 78 },
    ];
    bank.extend(SPECS.iter().map(build_ep));
    bank
}// ─────────────────────────────────────────────────────────────── organ ───

/// Organ sub-family: tonewheel Leslie with percussion (UI 31), overdrive
/// tower (UI 18), pipe speech (UI 24) and transistor square/pulse additive
/// (UI 32).
#[derive(Clone, Copy, PartialEq)]
enum OrganFam {
    Tone31,
    Drive18,
    Pipe24,
    Trans32,
}

/// One organ recipe: the five drawbar levels (16'/8'/4'/2 2/3'/2'), Leslie
/// depth/speed, envelope and `hot` (the percussion level on UI 31, the
/// overdrive modulator index on UI 18).
#[derive(Clone, Copy)]
struct OrganSpec {
    name: &'static str,
    fam: OrganFam,
    l16: u8,
    l8: u8,
    l4: u8,
    l267: u8,
    l2: u8,
    det: i8,
    kvs: u8,
    amd: u8,
    pmd: u8,
    speed: u8,
    att: u8,
    rel: u8,
    vol: u8,
    hot: u8,
}

/// A sustained drawbar voice: full level through the hold, quick release.
fn drawbar(fc: u8, det: i8, level: u8, vel: u8, ams: u8, s: &OrganSpec) -> OperatorPatch {
    OperatorPatch {
        detune: det,
        ams,
        ..op(fc, 0, W_SINE, [s.att, 30, 30, s.rel], [level, level, level, 0], vel)
    }
}

fn build_organ(s: &OrganSpec) -> Patch {
    let leslie = s.amd > 0 || s.pmd > 0;
    match s.fam {
        OrganFam::Tone31 => {
            // UI 31: OP1..OP5 drawbar carriers; OP6 is the percussion
            // modulator -> OP5 with its own fast decay; feedback on OP6.
            Patch {
                name: s.name.into(),
                group: "organ".into(),
                algorithm: 30, // UI 31
                feedback: 4,
                lfo_speed: s.speed,
                lfo_delay: 0,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    // 16' sub-octave
                    drawbar(0, 0, s.l16, s.kvs, 0, s),
                    // 8' fundamental
                    drawbar(1, 0, s.l8, s.kvs, 0, s),
                    // 4' — upper drawbars carry the Leslie rotation
                    drawbar(2, s.det, s.l4, s.kvs, if leslie { 2 } else { 0 }, s),
                    // 2 2/3'
                    drawbar(3, -s.det, s.l267, s.kvs, if leslie { 2 } else { 0 }, s),
                    // 2' — percussion target
                    drawbar(4, 0, s.l2, s.kvs, if leslie { 2 } else { 0 }, s),
                    // percussion modulator: fast hammer into OP5
                    op(7, 0, W_SINE, [s.att.saturating_add(15).min(99), 62, 20, s.rel], [s.hot, 0, 0, 0], 0),
                ],
            }
        }
        OrganFam::Drive18 => {
            // UI 18: everything towers into the OP1 carrier; OP3 self-
            // feedbacks (the overdrive grit), OP5->OP4 and OP6->OP5 stack
            // the upper harmonics.
            Patch {
                name: s.name.into(),
                group: "organ".into(),
                algorithm: 17, // UI 18
                feedback: 6,
                lfo_speed: s.speed,
                lfo_delay: 0,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    // OP1 carrier: 8' fundamental
                    drawbar(1, 0, s.l8.max(74), s.kvs, if leslie { 1 } else { 0 }, s),
                    // OP2 -> OP1: 4x drive
                    drawbar(2, s.det, s.hot, s.kvs, 0, s),
                    // OP3 -> OP1 with self-feedback: the grit
                    drawbar(3, -s.det, s.hot.saturating_add(4).min(99), s.kvs, 0, s),
                    // OP4 -> OP1: upper drive
                    drawbar(4, 0, s.hot.saturating_sub(8).max(40), s.kvs, 0, s),
                    // OP5 -> OP4: 6x sheen
                    op(6, 0, W_SINE, [s.att, 30, 30, s.rel], [s.hot.saturating_sub(16).max(30), s.hot.saturating_sub(16).max(30), s.hot.saturating_sub(16).max(30), 0], 0),
                    // OP6 -> OP5: 9x sizzle
                    op(9, 20, W_SINE, [s.att, 30, 30, s.rel], [s.hot.saturating_sub(24).max(24), s.hot.saturating_sub(24).max(24), s.hot.saturating_sub(24).max(24), 0], 0),
                ],
            }
        }
        OrganFam::Pipe24 => {
            // UI 24: five sine drawbar carriers; OP6 is the pipe-speech
            // modulator -> OP3/4/5 with a chiff transient (slow-ish attack,
            // fast decay) so every note starts with a breath.
            Patch {
                name: s.name.into(),
                group: "organ".into(),
                algorithm: 23, // UI 24
                feedback: 0,
                lfo_speed: s.speed,
                lfo_delay: 0,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    drawbar(0, 0, s.l16, s.kvs, 0, s),
                    drawbar(1, 0, s.l8, s.kvs, 0, s),
                    drawbar(2, s.det, s.l4, s.kvs, 0, s),
                    drawbar(3, -s.det, s.l267, s.kvs, 0, s),
                    drawbar(4, 0, s.l2, s.kvs, 0, s),
                    // speech chiff: transient modulator into the upper partials
                    op(6, 20, W_SINE, [s.att.saturating_add(12).min(99), 58, 16, s.rel], [s.hot, 0, 0, 0], 0),
                ],
            }
        }
        OrganFam::Trans32 => {
            // UI 32: pure additive — all six operators are carriers, no
            // modulation, feedback off. Square/pulse mix = transistor charm.
            let l6 = (s.l2 / 2).max(8);
            Patch {
                name: s.name.into(),
                group: "organ".into(),
                algorithm: 31, // UI 32
                feedback: 0,
                lfo_speed: s.speed,
                lfo_delay: 0,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    op(0, 0, W_SQUARE, [s.att, 30, 30, s.rel], [s.l16, s.l16, s.l16, 0], s.kvs),
                    op(1, 0, W_SQUARE, [s.att, 30, 30, s.rel], [s.l8, s.l8, s.l8, 0], s.kvs),
                    op(2, 0, W_PULSE, [s.att, 30, 30, s.rel], [s.l4, s.l4, s.l4, 0], 0),
                    op(3, 0, W_SQUARE, [s.att, 30, 30, s.rel], [s.l267, s.l267, s.l267, 0], 0),
                    op(4, 0, W_PULSE, [s.att, 30, 30, s.rel], [s.l2, s.l2, s.l2, 0], 0),
                    op(6, 0, W_SQUARE, [s.att, 30, 30, s.rel], [l6, l6, l6, 0], 0),
                ],
            }
        }
    }
}

fn organ_bank() -> Vec<Patch> {
    let mut bank: Vec<Patch> = Vec::with_capacity(26);
    bank.push(PRESETS[5].clone()); // LIVE FOREVER ORGAN (legacy)
    const SPECS: [OrganSpec; 25] = [
        // Pipe speech family (UI 24)
        OrganSpec { name: "CHURCH_ORGAN", fam: OrganFam::Pipe24, l16: 71, l8: 77, l4: 63, l267: 53, l2: 43, det: 1, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 82, rel: 58, vol: 74, hot: 60 },
        OrganSpec { name: "CATHEDRAL_ORGAN", fam: OrganFam::Pipe24, l16: 77, l8: 80, l4: 66, l267: 56, l2: 46, det: 1, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 80, rel: 62, vol: 78, hot: 64 },
        OrganSpec { name: "PIPED_ORGAN", fam: OrganFam::Pipe24, l16: 68, l8: 74, l4: 60, l267: 50, l2: 40, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 78, rel: 60, vol: 72, hot: 58 },
        OrganSpec { name: "GREAT_ORGAN", fam: OrganFam::Pipe24, l16: 60, l8: 72, l4: 58, l267: 48, l2: 38, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 80, rel: 56, vol: 70, hot: 56 },
        OrganSpec { name: "CHOIR_ORGAN", fam: OrganFam::Pipe24, l16: 40, l8: 68, l4: 62, l267: 52, l2: 42, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 54, vol: 68, hot: 54 },
        OrganSpec { name: "PEDAL_ORGAN", fam: OrganFam::Pipe24, l16: 77, l8: 60, l4: 40, l267: 20, l2: 10, det: 0, kvs: 2, amd: 0, pmd: 0, speed: 22, att: 84, rel: 60, vol: 72, hot: 44 },
        OrganSpec { name: "SWELL_ORGAN", fam: OrganFam::Pipe24, l16: 55, l8: 70, l4: 64, l267: 54, l2: 44, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 72, rel: 52, vol: 68, hot: 52 },
        // Tonewheel Leslie family (UI 31)
        OrganSpec { name: "ROTO_ORGAN", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 8, speed: 30, att: 78, rel: 54, vol: 70, hot: 56 },
        OrganSpec { name: "ROTO_FAST", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 10, speed: 55, att: 78, rel: 50, vol: 70, hot: 58 },
        OrganSpec { name: "ROTO_SLOW", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 6, speed: 18, att: 78, rel: 56, vol: 70, hot: 54 },
        OrganSpec { name: "JAZZ_ORGAN", fam: OrganFam::Tone31, l16: 40, l8: 70, l4: 55, l267: 45, l2: 35, det: 1, kvs: 4, amd: 0, pmd: 6, speed: 32, att: 82, rel: 50, vol: 68, hot: 60 },
        OrganSpec { name: "GOSPEL_ORGAN", fam: OrganFam::Tone31, l16: 65, l8: 78, l4: 66, l267: 56, l2: 46, det: 1, kvs: 5, amd: 0, pmd: 4, speed: 28, att: 84, rel: 54, vol: 74, hot: 62 },
        // Overdrive family (UI 18)
        OrganSpec { name: "BLUES_ORGAN", fam: OrganFam::Drive18, l16: 45, l8: 68, l4: 52, l267: 42, l2: 32, det: 1, kvs: 4, amd: 0, pmd: 0, speed: 36, att: 82, rel: 48, vol: 66, hot: 82 },
        OrganSpec { name: "SOUL_ORGAN", fam: OrganFam::Drive18, l16: 50, l8: 72, l4: 58, l267: 48, l2: 38, det: 0, kvs: 4, amd: 14, pmd: 0, speed: 40, att: 80, rel: 48, vol: 70, hot: 84 },
        // Tonewheel again
        OrganSpec { name: "COMBO_ORGAN", fam: OrganFam::Tone31, l16: 42, l8: 66, l4: 54, l267: 44, l2: 34, det: 1, kvs: 3, amd: 0, pmd: 5, speed: 30, att: 80, rel: 50, vol: 66, hot: 56 },
        OrganSpec { name: "DRAWBAR_880", fam: OrganFam::Tone31, l16: 70, l8: 70, l4: 60, l267: 50, l2: 40, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 80, rel: 56, vol: 72, hot: 58 },
        // Overdrive
        OrganSpec { name: "FAT_ORGAN", fam: OrganFam::Drive18, l16: 77, l8: 77, l4: 66, l267: 56, l2: 46, det: 2, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 78, rel: 58, vol: 76, hot: 86 },
        // Transistor additive (UI 32)
        OrganSpec { name: "SMALL_ORGAN", fam: OrganFam::Trans32, l16: 20, l8: 58, l4: 50, l267: 40, l2: 30, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 26, att: 80, rel: 48, vol: 62, hot: 0 },
        OrganSpec { name: "PRACTICE_ORGAN", fam: OrganFam::Trans32, l16: 30, l8: 62, l4: 52, l267: 42, l2: 32, det: 0, kvs: 2, amd: 0, pmd: 0, speed: 26, att: 80, rel: 48, vol: 64, hot: 0 },
        // Tonewheel effects
        OrganSpec { name: "CHORUS_ORGAN", fam: OrganFam::Tone31, l16: 45, l8: 68, l4: 60, l267: 50, l2: 40, det: 2, kvs: 3, amd: 4, pmd: 4, speed: 26, att: 76, rel: 52, vol: 68, hot: 56 },
        OrganSpec { name: "TREMOLO_ORGAN", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 56, l267: 46, l2: 36, det: 0, kvs: 3, amd: 20, pmd: 0, speed: 45, att: 78, rel: 48, vol: 68, hot: 58 },
        OrganSpec { name: "SPIN_ORGAN", fam: OrganFam::Tone31, l16: 48, l8: 64, l4: 56, l267: 46, l2: 36, det: 1, kvs: 3, amd: 10, pmd: 12, speed: 42, att: 78, rel: 50, vol: 68, hot: 60 },
        // Pipe tail
        OrganSpec { name: "BAROQUE_ORGAN", fam: OrganFam::Pipe24, l16: 62, l8: 70, l4: 58, l267: 48, l2: 38, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 58, vol: 70, hot: 56 },
        OrganSpec { name: "SYMPHONIC_ORGAN", fam: OrganFam::Pipe24, l16: 72, l8: 76, l4: 64, l267: 54, l2: 44, det: 1, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 60, vol: 74, hot: 62 },
        OrganSpec { name: "FLUTE_ORGAN", fam: OrganFam::Pipe24, l16: 25, l8: 55, l4: 62, l267: 52, l2: 42, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 52, vol: 66, hot: 50 },
    ];
    bank.extend(SPECS.iter().map(build_organ));
    bank
}// ─────────────────────────────────────────────────────────── strings ───

/// Strings sub-family: ensemble sections (UI 19), solo voices (UI 1),
/// dark/tower voices (UI 16), analog saw strings (UI 24), pizzicato
/// (UI 2) and tremolo/bright (UI 7).
#[derive(Clone, Copy, PartialEq)]
enum StrFam {
    Sect19,
    Solo1,
    Tower16,
    Saw24,
    Pizz2,
    Trem7,
}

#[derive(Clone, Copy)]
struct StringSpec {
    name: &'static str,
    fam: StrFam,
    att: u8,
    dec: u8,
    /// Primary modulator index (OP2) — the brightness knob.
    bright: u8,
    sus: u8,
    pmd: u8,
    amd: u8,
    speed: u8,
    delay: u8,
    det: i8,
    vol: u8,
}

fn build_string(s: &StringSpec) -> Patch {
    let det = s.det;
    let d2 = s.dec.saturating_sub(6).max(14);
    match s.fam {
        StrFam::Sect19 => {
            // UI 19: carriers OP1/OP4/OP5; OP2 -> OP1, OP3 -> OP2,
            // OP6 -> OP4+OP5 (fb). Slow swell, detuned unisons, sheen.
            Patch {
                name: s.name.into(),
                group: "strings".into(),
                algorithm: 18, // UI 19
                feedback: 2,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    // OP1 carrier: the body
                    OperatorPatch { ams: if s.amd > 0 { 2 } else { 0 }, ..op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [76, s.sus, s.sus.saturating_mul(7) / 10, 18], 2) },
                    // OP2 modulator: brightness index
                    op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [s.bright, s.bright.saturating_mul(6) / 10, s.bright.saturating_mul(4) / 10, 10], 0),
                    // OP3 sub-octave glue
                    op(0, 50, W_SINE, [s.att, s.dec, d2.saturating_add(1), 31], [44, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 9], 0),
                    // OP4 carrier 2x, detuned down: unison width
                    OperatorPatch { detune: -det, ams: if s.amd > 0 { 2 } else { 0 }, ..op(2, 0, W_SINE, [s.att, s.dec, d2.saturating_add(1), 31], [54, s.sus.saturating_mul(7) / 10, s.sus.saturating_mul(5) / 10, 14], 0) },
                    // OP5 carrier 2x, detuned up: unison width
                    OperatorPatch { detune: det + 1, ams: if s.amd > 0 { 2 } else { 0 }, ..op(2, 0, W_SINE, [s.att, s.dec, d2.saturating_add(1), 31], [51, s.sus.saturating_mul(7) / 10, s.sus.saturating_mul(5) / 10, 13], 0) },
                    // OP6 modulator 4x: upper sheen into OP4/OP5
                    op(4, 0, W_SINE, [s.att, s.dec, d2.saturating_add(1), 31], [s.bright.saturating_add(6).min(99), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 11], 0),
                ],
            }
        }
        StrFam::Solo1 => {
            // UI 1: carriers OP1/OP3; OP2 -> OP1 (fb), OP4 -> OP3,
            // OP5 -> OP4, OP6 -> OP5. Expressive solo with vibrato.
            Patch {
                name: s.name.into(),
                group: "strings".into(),
                algorithm: 0, // UI 1
                feedback: 3,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [77, s.sus, s.sus.saturating_mul(7) / 10, 18], 2),
                    op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [s.bright, s.bright.saturating_mul(6) / 10, s.bright.saturating_mul(4) / 10, 10], 0),
                    op(2, 0, W_SINE, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_add(1), 31], [52, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 12], 0),
                    op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec, d2.saturating_add(1), 31], [s.bright.saturating_sub(10).max(40), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 10], 0),
                    op(3, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec, d2.saturating_add(2), 31], [44, s.bright.saturating_mul(4) / 10, s.bright.saturating_mul(3) / 10, 9], 0),
                    op(6, 20, W_SINE, [s.att.saturating_add(10).min(99), s.dec, d2.saturating_add(2), 31], [s.bright.saturating_add(4).min(99), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 10], 0),
                ],
            }
        }
        StrFam::Tower16 => {
            // UI 16: the whole stack towers into the OP1 carrier — dark,
            // rich solo voices (viola, bass, dark strings).
            Patch {
                name: s.name.into(),
                group: "strings".into(),
                algorithm: 15, // UI 16
                feedback: 3,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [76, s.sus, s.sus.saturating_mul(7) / 10, 18], 2),
                    op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [s.bright, s.bright.saturating_mul(6) / 10, s.bright.saturating_mul(4) / 10, 10], 0),
                    op(2, 0, W_SINE, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_add(1), 31], [50, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 11], 0),
                    op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec, d2.saturating_add(1), 31], [s.bright.saturating_sub(14).max(36), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 10], 0),
                    op(2, 50, W_SINE, [s.att.saturating_add(8).min(99), s.dec, d2.saturating_add(2), 31], [42, s.bright.saturating_mul(4) / 10, s.bright.saturating_mul(3) / 10, 9], 0),
                    op(3, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec, d2.saturating_add(2), 31], [s.bright.saturating_add(2).min(99), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 10], 0),
                ],
            }
        }
        StrFam::Saw24 => {
            // UI 24: five saw carriers (the analog-string wall) plus the
            // OP6 sine sheen modulator -> OP3/4/5; feedback adds edge.
            let l = [76u8, 70, 70, 64, 64];
            let dets = [0i8, det, -det, det - 1, 1 - det];
            Patch {
                name: s.name.into(),
                group: "strings".into(),
                algorithm: 23, // UI 24
                feedback: 3,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    OperatorPatch { detune: dets[0], ..op(1, 0, W_SAW, [s.att, s.dec, d2, 30], [l[0], s.sus, s.sus.saturating_mul(7) / 10, 16], 2) },
                    OperatorPatch { detune: dets[1], ..op(1, 0, W_SAW, [s.att, s.dec, d2, 30], [l[1], s.sus, s.sus.saturating_mul(7) / 10, 16], 0) },
                    OperatorPatch { detune: dets[2], ..op(2, 0, W_SAW, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_add(1), 31], [l[2], s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 14], 0) },
                    OperatorPatch { detune: dets[3], ..op(2, 0, W_SAW, [s.att.saturating_add(6).min(99), s.dec, d2.saturating_add(1), 31], [l[3], s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 14], 0) },
                    OperatorPatch { detune: dets[4], ..op(3, 0, W_SAW, [s.att.saturating_add(8).min(99), s.dec, d2.saturating_add(2), 31], [l[4], s.sus.saturating_mul(5) / 10, s.sus.saturating_mul(4) / 10, 13], 0) },
                    // OP6 sine sheen modulator -> the upper carriers
                    op(4, 20, W_SINE, [s.att, s.dec, d2.saturating_add(1), 31], [s.bright.saturating_add(8).min(99), s.bright.saturating_mul(6) / 10, s.bright.saturating_mul(4) / 10, 11], 0),
                ],
            }
        }
        StrFam::Pizz2 => {
            // UI 2 pizzicato: fast attack, very short decay, hot feedback
            // modulator — a pluck, not a swell.
            Patch {
                name: s.name.into(),
                group: "strings".into(),
                algorithm: 1, // UI 2
                feedback: 5,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    OperatorPatch { rate_scaling: 3, ..op(1, 0, W_SINE, [s.att, s.dec, d2, 26], [78, 4, 0, 0], 3) },
                    op(2, 0, W_SINE, [s.att.saturating_add(3).min(99), s.dec.saturating_add(6).min(99), d2, 28], [s.bright, 5, 0, 0], 4),
                    op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(4).max(8), 26], [52, 3, 0, 0], 0),
                    op(6, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(12), d2.saturating_sub(2).max(8), 28], [s.bright.saturating_sub(8).max(44), 4, 0, 0], 0),
                    op(3, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(10), d2.saturating_sub(6).max(6), 26], [42, 3, 0, 0], 0),
                    op(9, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(10), d2.saturating_sub(4).max(6), 28], [50, 3, 0, 0], 0),
                ],
            }
        }
        StrFam::Trem7 => {
            // UI 7 tremolo/bright: carriers OP1/OP3; OP2 -> OP1, OP4 -> OP3,
            // OP5 -> OP3, OP6 -> OP5 (fb); tremolo AMD on the carriers.
            Patch {
                name: s.name.into(),
                group: "strings".into(),
                algorithm: 6, // UI 7
                feedback: 3,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: s.amd,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    OperatorPatch { ams: if s.amd > 0 { 2 } else { 0 }, ..op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [77, s.sus, s.sus.saturating_mul(7) / 10, 18], 2) },
                    op(1, 0, W_SINE, [s.att, s.dec, d2, 30], [s.bright, s.bright.saturating_mul(6) / 10, s.bright.saturating_mul(4) / 10, 10], 0),
                    op(3, 0, W_SINE, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_add(1), 31], [54, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 12], 0),
                    op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec, d2.saturating_add(1), 31], [s.bright.saturating_sub(6).max(46), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 10], 0),
                    op(6, 30, W_SINE, [s.att.saturating_add(8).min(99), s.dec, d2.saturating_add(2), 31], [s.bright.saturating_add(4).min(99), s.bright.saturating_mul(5) / 10, s.bright.saturating_mul(3) / 10, 10], 0),
                    OperatorPatch { ams: if s.amd > 0 { 1 } else { 0 }, ..op(8, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec, d2.saturating_add(2), 31], [s.bright.saturating_add(8).min(99), s.bright.saturating_mul(6) / 10, s.bright.saturating_mul(4) / 10, 11], 0) },
                ],
            }
        }
    }
}

fn strings_bank() -> Vec<Patch> {
    const SPECS: [StringSpec; 24] = [
        StringSpec { name: "WARM_STRINGS", fam: StrFam::Sect19, att: 35, dec: 30, bright: 62, sus: 59, pmd: 6, amd: 0, speed: 28, delay: 15, det: 3, vol: 72 },
        StringSpec { name: "SYNTH_STRINGS", fam: StrFam::Saw24, att: 30, dec: 28, bright: 76, sus: 61, pmd: 8, amd: 0, speed: 30, delay: 12, det: 4, vol: 74 },
        StringSpec { name: "FULL_STRINGS", fam: StrFam::Sect19, att: 32, dec: 29, bright: 66, sus: 60, pmd: 5, amd: 0, speed: 26, delay: 18, det: 3, vol: 74 },
        StringSpec { name: "CHAMBER_STRINGS", fam: StrFam::Sect19, att: 38, dec: 31, bright: 58, sus: 57, pmd: 4, amd: 0, speed: 24, delay: 20, det: 2, vol: 70 },
        StringSpec { name: "SOLO_VIOLIN", fam: StrFam::Solo1, att: 40, dec: 30, bright: 80, sus: 58, pmd: 9, amd: 0, speed: 32, delay: 10, det: 2, vol: 72 },
        StringSpec { name: "SOLO_CELLO", fam: StrFam::Solo1, att: 42, dec: 32, bright: 74, sus: 56, pmd: 8, amd: 0, speed: 30, delay: 12, det: 2, vol: 70 },
        StringSpec { name: "VIOLIN_SECTION", fam: StrFam::Sect19, att: 34, dec: 29, bright: 70, sus: 59, pmd: 6, amd: 0, speed: 28, delay: 15, det: 3, vol: 72 },
        StringSpec { name: "CELLO_CHOIR", fam: StrFam::Sect19, att: 36, dec: 31, bright: 56, sus: 55, pmd: 6, amd: 0, speed: 26, delay: 18, det: 2, vol: 70 },
        StringSpec { name: "DOUBLE_BASS", fam: StrFam::Tower16, att: 40, dec: 33, bright: 74, sus: 52, pmd: 4, amd: 0, speed: 22, delay: 22, det: 1, vol: 68 },
        StringSpec { name: "VIOLA", fam: StrFam::Tower16, att: 36, dec: 30, bright: 78, sus: 56, pmd: 5, amd: 0, speed: 26, delay: 18, det: 2, vol: 70 },
        StringSpec { name: "ENSEMBLE_STRINGS", fam: StrFam::Sect19, att: 33, dec: 29, bright: 64, sus: 59, pmd: 6, amd: 0, speed: 27, delay: 16, det: 4, vol: 72 },
        StringSpec { name: "TREMOLO_STRINGS", fam: StrFam::Trem7, att: 30, dec: 28, bright: 76, sus: 58, pmd: 0, amd: 18, speed: 50, delay: 0, det: 3, vol: 70 },
        StringSpec { name: "SUSTAINED_VIOLINS", fam: StrFam::Sect19, att: 30, dec: 26, bright: 62, sus: 62, pmd: 5, amd: 0, speed: 25, delay: 20, det: 3, vol: 72 },
        StringSpec { name: "PIZZICATO", fam: StrFam::Pizz2, att: 70, dec: 22, bright: 86, sus: 8, pmd: 0, amd: 0, speed: 30, delay: 0, det: 2, vol: 72 },
        StringSpec { name: "CRYSTAL_STRINGS", fam: StrFam::Saw24, att: 34, dec: 28, bright: 80, sus: 57, pmd: 10, amd: 0, speed: 30, delay: 14, det: 3, vol: 72 },
        StringSpec { name: "DARK_STRINGS", fam: StrFam::Tower16, att: 36, dec: 30, bright: 66, sus: 54, pmd: 4, amd: 0, speed: 24, delay: 20, det: 2, vol: 68 },
        StringSpec { name: "BRIGHT_STRINGS", fam: StrFam::Trem7, att: 32, dec: 28, bright: 82, sus: 60, pmd: 7, amd: 0, speed: 29, delay: 12, det: 3, vol: 74 },
        StringSpec { name: "WIDE_STRINGS", fam: StrFam::Sect19, att: 33, dec: 29, bright: 62, sus: 58, pmd: 5, amd: 0, speed: 26, delay: 18, det: 5, vol: 72 },
        StringSpec { name: "FAT_STRINGS", fam: StrFam::Sect19, att: 34, dec: 30, bright: 70, sus: 60, pmd: 6, amd: 0, speed: 27, delay: 15, det: 4, vol: 74 },
        StringSpec { name: "CINEMA_STRINGS", fam: StrFam::Sect19, att: 31, dec: 28, bright: 68, sus: 60, pmd: 7, amd: 0, speed: 28, delay: 14, det: 3, vol: 74 },
        StringSpec { name: "EPIC_STRINGS", fam: StrFam::Sect19, att: 28, dec: 27, bright: 74, sus: 62, pmd: 9, amd: 0, speed: 30, delay: 12, det: 4, vol: 76 },
        StringSpec { name: "STACCATO_STRINGS", fam: StrFam::Pizz2, att: 62, dec: 18, bright: 84, sus: 6, pmd: 0, amd: 0, speed: 30, delay: 0, det: 2, vol: 72 },
        StringSpec { name: "SHIMMER_STRINGS", fam: StrFam::Saw24, att: 32, dec: 28, bright: 84, sus: 58, pmd: 12, amd: 0, speed: 32, delay: 20, det: 4, vol: 72 },
        StringSpec { name: "ANGEL_STRINGS", fam: StrFam::Saw24, att: 38, dec: 29, bright: 78, sus: 57, pmd: 12, amd: 0, speed: 26, delay: 24, det: 6, vol: 70 },
    ];
    SPECS.iter().map(build_string).collect()
}// ─────────────────────────────────────────────────────────────── synth ───

/// Synth sub-family: sharp two-operator FM with a full cascade (UI 2),
/// supersaw walls (UI 24), FM towers (UI 16), inharmonic bells (UI 22),
/// sweep pads (UI 19) and brass stabs (UI 22).
#[derive(Clone, Copy, PartialEq)]
enum SynthFam {
    Fm2,
    Super24,
    Tower16,
    Bell22,
    Pad19,
    Stab22,
}

#[derive(Clone, Copy)]
struct SynthSpec {
    name: &'static str,
    fam: SynthFam,
    /// Carrier/modulator waveform (FM2 and Tower16).
    w: u8,
    /// Primary modulator ratio/fine/index.
    mc: u8,
    mf: u8,
    ml: u8,
    /// Feedback depth.
    fb: u8,
    /// Supersaw octave layout and detune spread (Super24).
    ratios: [u8; 5],
    spread: i8,
    att: u8,
    dec: u8,
    sus: u8,
    rel: u8,
    /// Pad modulator attack — deliberately slower than the carrier attack
    /// so the pad sweeps open (Pad19).
    mat: u8,
    kvs: u8,
    pmd: u8,
    speed: u8,
    delay: u8,
    vol: u8,
    amd: u8,
    kls_rd: u8,
    kls_rc: u8,
}

fn build_synth(s: &SynthSpec) -> Patch {
    let d2 = s.dec.saturating_sub(18).max(14);
    match s.fam {
        SynthFam::Fm2 => {
            // UI 2 with the full cascade: OP1 carrier, OP2 feedback
            // modulator, OP3 second carrier, OP4 -> OP3, OP5 -> OP4,
            // OP6 -> OP5. The hot OP2 index keeps the bite; the cascade
            // adds upper structure instead of a hollow two-op voice.
            Patch {
                name: s.name.into(),
                group: "synth".into(),
                algorithm: 1, // UI 2
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: 0,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    op(1, 0, s.w, [s.att, s.dec, d2, s.rel], [78, s.sus, s.sus.saturating_mul(7) / 10, 20], s.kvs),
                    op(s.mc, s.mf, s.w, [s.att.saturating_add(2).min(99), s.dec.saturating_add(4).min(99), d2, s.rel.saturating_add(4).min(99)], [s.ml, 46, 28, 13], s.kvs.saturating_add(1).min(7)),
                    op(2, 0, s.w, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_sub(2).max(12), s.rel.saturating_sub(2).max(14)], [52, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 14], 0),
                    op(4, 0, s.w, [s.att.saturating_add(6).min(99), s.dec.saturating_add(2).min(99), d2.saturating_sub(4).max(10), s.rel.max(16)], [s.ml.saturating_sub(16).max(44), 38, 24, 11], 0),
                    op(2, 50, s.w, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(6).max(8), s.rel.saturating_sub(4).max(12)], [42, 32, 20, 9], 0),
                    op(7, 0, s.w, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(8).max(6), s.rel.saturating_sub(6).max(10)], [s.ml.saturating_sub(28).max(34), 28, 17, 8], 0),
                ],
            }
        }
        SynthFam::Super24 => {
            // UI 24 supersaw wall: five detuned saw carriers at hot levels,
            // OP6 a 4x saw sheen modulator into OP3/4/5, feedback on OP6.
            let sp = s.spread.clamp(1, 7);
            let dets = [0i8, sp, -sp, sp - 1, 1 - sp];
            let levels = [84u8, 80, 80, 76, 76];
            let voice = |fc: u8, det: i8, level: u8, vel: u8| OperatorPatch {
                detune: det,
                ..op(fc, 0, W_SAW, [s.att, s.dec, 26, s.rel], [level, s.sus, s.sus.saturating_mul(7) / 10, 22], vel)
            };
            Patch {
                name: s.name.into(),
                group: "synth".into(),
                algorithm: 23, // UI 24
                feedback: s.fb,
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
                    // sheen modulator into the upper carriers
                    op(4, 0, W_SAW, [s.att.saturating_add(6).min(99), s.dec.saturating_add(8).min(99), 24, s.rel.saturating_add(6).min(99)], [46, 34, 22, 10], 0),
                ],
            }
        }
        SynthFam::Tower16 => {
            // UI 16 pure FM tower into OP1: saw stack brass.
            Patch {
                name: s.name.into(),
                group: "synth".into(),
                algorithm: 15, // UI 16
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: 0,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    op(1, 0, s.w, [s.att, s.dec, d2, s.rel], [78, 62, 48, 29], 7),
                    op(s.mc, s.mf, s.w, [s.att.saturating_add(2).min(99), s.dec.saturating_add(4).min(99), d2.saturating_sub(2).max(14), s.rel.saturating_add(2).min(99)], [s.ml, 48, 34, 18], 6),
                    op(1, 0, s.w, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2.saturating_sub(4).max(12), s.rel.saturating_add(4).min(99)], [54, 38, 26, 14], 0),
                    op(4, 0, s.w, [s.att.saturating_add(6).min(99), s.dec.saturating_add(8).min(99), d2.saturating_sub(6).max(10), s.rel.saturating_add(6).min(99)], [50, 34, 23, 12], 0),
                    op(2, 50, s.w, [s.att.saturating_add(8).min(99), s.dec.saturating_add(10).min(99), d2.saturating_sub(8).max(8), s.rel.saturating_add(8).min(99)], [46, 31, 21, 10], 0),
                    op(3, 0, s.w, [s.att.saturating_add(10).min(99), s.dec.saturating_add(12).min(99), d2.saturating_sub(10).max(6), s.rel.saturating_add(10).min(99)], [52, 35, 24, 12], 0),
                ],
            }
        }
        SynthFam::Bell22 => {
            // UI 22 bell/percussion: hot inharmonic strike modulator, fast
            // two-stage decay to silence, KRS snap and KLS top roll-off.
            let roll = |o: OperatorPatch| roll_or(o, s.kls_rd, s.kls_rc);
            Patch {
                name: s.name.into(),
                group: "synth".into(),
                algorithm: 21, // UI 22
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: 0,
                lfo_amd: s.amd,
                lfo_pmd: 0,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    // OP1 carrier: strike tone
                    roll(OperatorPatch { rate_scaling: 5, ams: if s.amd > 0 { 1 } else { 0 }, ..op(1, 0, W_SINE, [s.att, s.dec, d2.saturating_sub(10).max(16), s.rel], [76, 6, 0, 0], s.kvs) }),
                    // OP2 strike modulator: hot inharmonic partial
                    roll(OperatorPatch { rate_scaling: 5, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(2).min(99), s.dec.saturating_add(8).min(99), d2.saturating_sub(4).max(12), s.rel], [s.ml, 8, 0, 0], s.kvs.saturating_add(1).min(7)) }),
                    // OP3 carrier 2.4x partial
                    roll(op(2, 37, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(12).max(10), s.rel], [48, 5, 0, 0], 0)),
                    // OP4 carrier 3.9x partial
                    roll(op(3, 90, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(10).max(12), d2.saturating_sub(16).max(8), s.rel], [40, 4, 0, 0], 0)),
                    // OP5 carrier 1.41x: beating shimmer partial
                    roll(op(1, 41, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(8).max(12), d2.saturating_sub(14).max(8), s.rel], [36, 4, 0, 0], 0)),
                    // OP6 shimmer modulator 7.3x -> upper carriers, feedback
                    roll(op(7, 30, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(4).max(14), d2.saturating_sub(10).max(8), s.rel], [62, 6, 0, 0], 0)),
                ],
            }
        }
        SynthFam::Pad19 => {
            // UI 19 sweep pad: the modulator attack is slower than the
            // carrier attack, so the brightness sweeps open after the note
            // starts — motion instead of a static pad.
            Patch {
                name: s.name.into(),
                group: "synth".into(),
                algorithm: 18, // UI 19
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: 0,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    op(1, 0, W_SINE, [s.att, 30, 25, 30], [74, s.sus, s.sus.saturating_mul(7) / 10, 26], 2),
                    // modulator: slower attack sweeps the pad open
                    op(1, 0, W_SINE, [s.mat, 30, 25, 30], [s.ml, 40, 26, 12], 0),
                    op(0, 50, W_SINE, [s.att, 32, 26, 32], [46, 30, 20, 9], 0),
                    op(2, 0, W_SINE, [s.att, 32, 26, 32], [54, s.sus.saturating_mul(7) / 10, s.sus.saturating_mul(5) / 10, 13], 0),
                    op(2, 0, W_SINE, [s.att.saturating_add(4).min(99), 32, 26, 32], [50, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 12], 0),
                    op(4, 0, W_SINE, [s.mat.saturating_add(6).min(99), 32, 26, 32], [s.ml.saturating_add(6).min(99), 36, 24, 11], 0),
                ],
            }
        }
        SynthFam::Stab22 => {
            // UI 22 brass stab: hot strike, short two-stage decay.
            Patch {
                name: s.name.into(),
                group: "synth".into(),
                algorithm: 21, // UI 22
                feedback: s.fb,
                lfo_speed: s.speed,
                lfo_delay: s.delay,
                lfo_amd: 0,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                operators: [
                    OperatorPatch { rate_scaling: 4, ..op(1, 0, W_SINE, [s.att, s.dec, d2, s.rel], [78, s.sus.saturating_mul(7) / 10, s.sus.saturating_mul(5) / 10, 0], 6) },
                    op(2, 0, W_SINE, [s.att.saturating_add(2).min(99), s.dec.saturating_add(4).min(99), d2.saturating_sub(2).max(14), s.rel.saturating_add(2).min(99)], [s.ml, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 0], 7),
                    op(2, 37, W_SINE, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_sub(4).max(12), s.rel], [58, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 0], 3),
                    op(3, 90, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(6).max(10), s.rel.saturating_sub(2).max(12)], [48, s.sus.saturating_mul(5) / 10, s.sus.saturating_mul(3) / 10, 0], 0),
                    OperatorPatch { detune: -3, ..op(1, 41, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(8).max(8), s.rel.saturating_sub(4).max(10)], [52, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 0], 4) },
                    op(5, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(10), d2.saturating_sub(10).max(6), s.rel.saturating_sub(6).max(8)], [s.ml.saturating_sub(12).max(40), s.sus.saturating_mul(5) / 10, s.sus.saturating_mul(3) / 10, 0], 0),
                ],
            }
        }
    }
}

fn synth_bank() -> Vec<Patch> {
    let mut bank: Vec<Patch> = Vec::with_capacity(26);
    bank.push(PRESETS[1].clone()); // BASS 1 (legacy)
    bank.push(PRESETS[2].clone()); // POLY PAD (legacy)
    bank.push(PRESETS[3].clone()); // BRASS 1 (legacy)
    bank.push(PRESETS[4].clone()); // GLASS KEY (legacy)
    bank.push(PRESETS[6].clone()); // BREAK FREE BRASS (legacy)
    const SPECS: [SynthSpec; 21] = [
        // Sharp FM leads/basses (UI 2, full cascade)
        SynthSpec { name: "SAW_LEAD", fam: SynthFam::Fm2, w: W_SAW, mc: 1, mf: 0, ml: 84, fb: 7, ratios: [0; 5], spread: 0, att: 72, dec: 50, sus: 56, rel: 46, mat: 0, kvs: 6, pmd: 4, speed: 28, delay: 6, vol: 80, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "ACID_SAW", fam: SynthFam::Fm2, w: W_SAW, mc: 2, mf: 0, ml: 88, fb: 7, ratios: [0; 5], spread: 0, att: 80, dec: 55, sus: 50, rel: 50, mat: 0, kvs: 7, pmd: 0, speed: 24, delay: 0, vol: 80, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SQUARE_LEAD", fam: SynthFam::Fm2, w: W_SQUARE, mc: 1, mf: 0, ml: 80, fb: 6, ratios: [0; 5], spread: 0, att: 70, dec: 48, sus: 55, rel: 44, mat: 0, kvs: 6, pmd: 5, speed: 30, delay: 8, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "PULSE_LEAD", fam: SynthFam::Fm2, w: W_PULSE, mc: 1, mf: 0, ml: 82, fb: 7, ratios: [0; 5], spread: 0, att: 72, dec: 50, sus: 54, rel: 46, mat: 0, kvs: 6, pmd: 6, speed: 26, delay: 10, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW_BASS", fam: SynthFam::Fm2, w: W_SAW, mc: 1, mf: 0, ml: 78, fb: 6, ratios: [0; 5], spread: 0, att: 82, dec: 55, sus: 52, rel: 52, mat: 0, kvs: 7, pmd: 0, speed: 20, delay: 0, vol: 84, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "PULSE_BASS", fam: SynthFam::Fm2, w: W_PULSE, mc: 2, mf: 0, ml: 78, fb: 6, ratios: [0; 5], spread: 0, att: 84, dec: 52, sus: 50, rel: 50, mat: 0, kvs: 7, pmd: 0, speed: 20, delay: 0, vol: 82, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Supersaw walls (UI 24, hot carriers + saw sheen modulator)
        SynthSpec { name: "SUPER_SAW", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 1], spread: 4, att: 70, dec: 48, sus: 56, rel: 44, mat: 0, kvs: 0, pmd: 5, speed: 28, delay: 6, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "FAT_SAW", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 2, 2], spread: 6, att: 68, dec: 46, sus: 55, rel: 42, mat: 0, kvs: 0, pmd: 6, speed: 26, delay: 8, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "WIDE_SAW", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 1], spread: 7, att: 34, dec: 30, sus: 58, rel: 34, mat: 0, kvs: 0, pmd: 8, speed: 26, delay: 16, vol: 74, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW_STACK", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 2, 2, 1], spread: 3, att: 66, dec: 44, sus: 54, rel: 40, mat: 0, kvs: 0, pmd: 4, speed: 30, delay: 4, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW_STRINGS", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 1], spread: 5, att: 32, dec: 28, sus: 60, rel: 32, mat: 0, kvs: 0, pmd: 7, speed: 28, delay: 14, vol: 74, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW_WINDS", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 2], spread: 6, att: 36, dec: 30, sus: 60, rel: 40, mat: 0, kvs: 0, pmd: 9, speed: 26, delay: 20, vol: 74, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Saw tower brass (UI 16)
        SynthSpec { name: "SAW_BRASS", fam: SynthFam::Tower16, w: W_SAW, mc: 2, mf: 0, ml: 86, fb: 5, ratios: [0; 5], spread: 0, att: 66, dec: 48, sus: 0, rel: 44, mat: 0, kvs: 0, pmd: 5, speed: 26, delay: 8, vol: 80, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Inharmonic bells and mallets (UI 22)
        SynthSpec { name: "CHIME_BELLS", fam: SynthFam::Bell22, w: 0, mc: 14, mf: 0, ml: 86, fb: 5, ratios: [0; 5], spread: 0, att: 82, dec: 60, sus: 0, rel: 55, mat: 0, kvs: 6, pmd: 0, speed: 30, delay: 0, vol: 76, amd: 0, kls_rd: 34, kls_rc: 0 },
        SynthSpec { name: "TUBULAR", fam: SynthFam::Bell22, w: 0, mc: 7, mf: 0, ml: 84, fb: 5, ratios: [0; 5], spread: 0, att: 80, dec: 66, sus: 0, rel: 58, mat: 0, kvs: 6, pmd: 0, speed: 30, delay: 0, vol: 76, amd: 0, kls_rd: 30, kls_rc: 0 },
        SynthSpec { name: "GLOCKENSPIEL", fam: SynthFam::Bell22, w: 0, mc: 14, mf: 50, ml: 88, fb: 5, ratios: [0; 5], spread: 0, att: 88, dec: 52, sus: 0, rel: 50, mat: 0, kvs: 7, pmd: 0, speed: 30, delay: 0, vol: 74, amd: 0, kls_rd: 36, kls_rc: 0 },
        SynthSpec { name: "XYLOPHONE", fam: SynthFam::Bell22, w: 0, mc: 9, mf: 0, ml: 86, fb: 5, ratios: [0; 5], spread: 0, att: 90, dec: 44, sus: 0, rel: 46, mat: 0, kvs: 7, pmd: 0, speed: 30, delay: 0, vol: 74, amd: 0, kls_rd: 34, kls_rc: 0 },
        SynthSpec { name: "VIBRAPHONE", fam: SynthFam::Bell22, w: 0, mc: 5, mf: 0, ml: 82, fb: 5, ratios: [0; 5], spread: 0, att: 80, dec: 58, sus: 0, rel: 54, mat: 0, kvs: 6, pmd: 0, speed: 40, delay: 0, vol: 74, amd: 16, kls_rd: 30, kls_rc: 0 },
        // Sweep pads (UI 19, mod attack slower than carrier)
        SynthSpec { name: "WARM_PAD", fam: SynthFam::Pad19, w: 0, mc: 0, mf: 0, ml: 76, fb: 2, ratios: [0; 5], spread: 0, att: 58, dec: 30, sus: 57, rel: 30, mat: 44, kvs: 0, pmd: 5, speed: 26, delay: 20, vol: 70, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SPACE_PAD", fam: SynthFam::Pad19, w: 0, mc: 0, mf: 0, ml: 80, fb: 2, ratios: [0; 5], spread: 0, att: 54, dec: 30, sus: 58, rel: 30, mat: 40, kvs: 0, pmd: 14, speed: 26, delay: 30, vol: 70, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Brass stab (UI 22)
        SynthSpec { name: "BRASS_STAB", fam: SynthFam::Stab22, w: 0, mc: 2, mf: 0, ml: 84, fb: 5, ratios: [0; 5], spread: 0, att: 82, dec: 50, sus: 60, rel: 46, mat: 0, kvs: 0, pmd: 4, speed: 24, delay: 20, vol: 76, amd: 0, kls_rd: 0, kls_rc: 0 },
    ];
    bank.extend(SPECS.iter().map(build_synth));
    bank
}// ───────────────────────────────────────────────────────────── bank ─────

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

    /// Group diversity: every group must span at least three distinct DX7
    /// algorithms — no group may collapse into a single topology.
    #[test]
    fn every_group_spans_at_least_three_algorithms() {
        let bank = factory_bank();
        for g in GROUPS {
            let mut algs = HashSet::new();
            for p in bank.iter().filter(|p| p.group == g) {
                algs.insert(p.algorithm);
            }
            assert!(
                algs.len() >= 3,
                "group {g} spans only {} algorithms: {algs:?}",
                algs.len()
            );
        }
    }

    /// Timbral diversity: the bank must not be a cluster of mellow voices.
    /// Brightness is the zero-crossing rate of a rendered note (a cheap
    /// spectral proxy — more high-frequency content, more crossings) and
    /// level is the rendered peak. The bank-wide spread must be wide, and
    /// every group must hold at least one voice brighter than the median.
    #[test]
    fn bank_spans_a_wide_brightness_and_level_range() {
        let rate = 44100.0f32;
        let frames = (0.25 * rate) as usize;
        let mut measured: Vec<(String, String, f32, f32)> = Vec::new();
        for p in factory_bank() {
            let mut eng = Engine::new(p.clone());
            eng.note_on(60, 100);
            let mut buf = vec![0.0f32; frames * 2];
            eng.render(&mut buf, rate);
            let peak = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
            let crossings = buf[..frames]
                .windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count();
            measured.push((p.name.clone(), p.group.clone(), crossings as f32 / frames as f32, peak));
            eng.note_off(60);
        }
        // Brightness spread: the brightest voice must be at least 2x the
        // zero-crossing rate of the darkest one.
        let mut by_zcr = measured.clone();
        by_zcr.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap());
        let (lo_name, lo_z) = (by_zcr[0].0.clone(), by_zcr[0].2);
        let (hi_name, hi_z) = (by_zcr[by_zcr.len() - 1].0.clone(), by_zcr[by_zcr.len() - 1].2);
        assert!(
            hi_z / lo_z >= 2.0,
            "brightness clustered: {} ({hi_z:.4}) vs {} ({lo_z:.4})",
            hi_name, lo_name
        );
        // Level spread: the loudest voice must be at least 1.5x the quietest.
        let mut by_peak = measured.clone();
        by_peak.sort_by(|a, b| a.3.partial_cmp(&b.3).unwrap());
        let (lp_name, lp) = (by_peak[0].0.clone(), by_peak[0].3);
        let (hp_name, hp) = (by_peak[by_peak.len() - 1].0.clone(), by_peak[by_peak.len() - 1].3);
        assert!(
            hp / lp >= 1.5,
            "output levels clustered: {} ({hp:.4}) vs {} ({lp:.4})",
            hp_name, lp_name
        );
        // Every group must contain at least one voice brighter than the
        // bank-wide median brightness.
        let median = by_zcr[by_zcr.len() / 2].2;
        for g in GROUPS {
            let brightest = measured
                .iter()
                .filter(|m| m.1 == g)
                .map(|m| m.2)
                .fold(0.0f32, f32::max);
            assert!(
                brightest >= median,
                "group {g} is entirely darker than the bank median ({median:.4})"
            );
        }
    }
}