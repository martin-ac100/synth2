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
//! * decays are two-stage with a real sustain knee wherever a decay exists:
//!   stage 1 drops the fundamental carrier ~12..18 dB at the (fast) rate2
//!   into a level2 knee of 56..70, stage 2 sings the knee down to level3 = 0
//!   at a slower rate3;
//! * bright sub-families carry keyboard level scaling roll-off (KLS, -LIN or
//!   -EXP right curve from the breakpoint up) on their MODULATORS only, so
//!   the top register tames instead of aliasing while the carriers keep full
//!   volume, and percussive sub-families use keyboard rate scaling (KRS) so
//!   high notes snap faster;
//! * tonal instruments (piano/organ/strings, except the bell/prepared/toy/
//!   glitter/sparkle voices) keep every active carrier on an integer ratio
//!   (`freq_fine == 0`) — unison width comes from `detune`, and fractional
//!   ratios are reserved for the inharmonic strike/bell/tine voices.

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
    /// UI 5: carriers OP1/OP3/OP5; OP2 -> OP1, OP4 -> OP3, OP6 -> OP5,
    /// fb on OP6. Rewired tine topology: OP5 carries the fundamental,
    /// OP6 the tine feedback modulator, OP1/OP2 the shimmer pair.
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

/// One piano voice recipe. `mc`/`mf`/`ml` set the primary modulator ratio,
/// fine offset and hot index; `fb` the feedback depth; `det` the UI 5 carrier
/// detune (-3..+3, unison width instead of inharmonic fine offsets); `shim`
/// the UI 5 OP1 shimmer-carrier level; `krs` speeds up high notes; `kls_rd`
/// (with curve `kls_rc`, hinge `kbp`) rolls the top register off above the
/// breakpoint when non-zero — modulators only, never carriers. The UI 22
/// color fields (`ml2`, `up3`, `up4`, `uni`) tune the warm family per voice:
/// OP2 sustain knee, the 2x/3x carrier levels and the OP1 unison detune.
/// `pmd` is the LFO pitch depth (dry acoustic voices run 0).
#[derive(Clone, Copy)]
struct PianoSpec {
    name: &'static str,
    fam: PianoFam,
    mc: u8,
    mf: u8,
    ml: u8,
    att: u8,
    dec: u8,
    /// Feedback depth (per instrument: UI 5 grands run 2..5 for character,
    /// warm/felt members 2, uprights/tines 4).
    fb: u8,
    /// UI 5 only: detune offset for the OP3/OP5 carrier pair — OP3 (2x)
    /// runs at `det - 2` and OP5 (1x) at `det + 1`, so the octave partial
    /// and the fundamental beat subtly against each other (-3..+3).
    det: i8,
    /// UI 5 only: OP1 shimmer carrier level1 (SHIMMER/BRIGHT run 54..68).
    shim: u8,
    krs: u8,
    kls_rd: u8,
    kls_rc: u8,
    /// KLS hinge (patch byte; 43 = C4). Mild modulator-only roll-offs run
    /// 45 so the tame starts a whole tone above the fundamental.
    kbp: u8,
    /// LFO pitch modulation depth (dry acoustic voices 0, shimmer/cinematic 2).
    pmd: u8,
    /// UI 22 only: OP2 level2 sustain knee (warm 52, felt 26, dark 36,
    /// strike 8); the builder clamps it to level1 so the decay never
    /// inverts.
    ml2: u8,
    /// UI 22 only: OP3 (2x) carrier level1 (46 warm, 30 dark, 28 felt).
    up3: u8,
    /// UI 22 only: OP4 (3x) carrier level1 (40 warm, 22 dark, 20 felt).
    up4: u8,
    /// UI 22 only: OP1 unison detune (-2 warm, -3 room, 0 strike).
    uni: i8,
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

/// Same roll-off but with an explicit KLS hinge (`bp`), for the piano
/// builder where the mild modulator-only KLS sits a whole tone above the
/// fundamental (byte 45) instead of the shared default (byte 43).
fn roll_kls(o: OperatorPatch, rd: u8, rc: u8, bp: u8) -> OperatorPatch {
    if rd > 0 {
        kls(o, bp, 0, rd, 0, rc)
    } else {
        o
    }
}

fn build_piano(s: &PianoSpec) -> Patch {
    let d2 = s.dec.saturating_sub(18).max(14);
    let rel = s.dec.saturating_sub(10).max(16);
    let roll = |o: OperatorPatch| roll_kls(o, s.kls_rd, s.kls_rc, s.kbp);
    // Velocity sensitivity: carriers track the key with a moderate depth and
    // the modulators run hotter (5..7), so soft notes play warmer instead of
    // thinner. No active carrier or primary modulator stays at velocity 0.
    let v_top = s.kvs.clamp(3, 4);
    let v_mid = s.kvs.saturating_sub(1).clamp(4, 5);
    let v_fund = s.kvs.clamp(5, 6);
    let v_mod = s.kvs.saturating_add(1).clamp(5, 7);
    match s.fam {
        PianoFam::Grand5 => Patch {
            name: s.name.into(),
            group: "piano".into(),
            algorithm: 4, // UI 5
            feedback: s.fb,
            lfo_speed: 30,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: s.pmd,
            lfo_wave: 4,
            volume: s.vol,
            osc_key_sync: true,
            reverb_mix: 0,
            reverb_decay: 55,
            reverb_damp: 45,
            chorus_mix: 0,
            // Concert-grand strike stretch: a fast R1 lifts the pitch a
            // hair sharp at the hammer moment (L1 = 51), R2 settles it
            // back to neutral — the inharmonic "stretch" of a real piano
            // attack, without touching the sustained pitch.
            peg_rates: [96, 78, 99, 99],
            peg_levels: [51, 50, 50, 50],
            operators: [
                // OP1 shimmer carrier: glassy top partial (OP2 drives it).
                // Carriers never carry the KLS roll-off — they keep full
                // volume so the top register stays audible. SHIMMER/BRIGHT
                // GRAND run the shimmer hot (54..68); the rest keep a
                // moderate top partial (38..50). The 4x partial decays
                // fastest of the carriers (+16 on rate2, +12 on rate3).
                // Balance via output_level (not a crushed level1): the
                // secondary carrier sits 11 dB under the fundamental with
                // headroom left for any +KLS curve.
                OperatorPatch { output_level: 88, rate_scaling: s.krs, ..op(4, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_add(16).min(97), d2.saturating_add(12).min(97), rel.saturating_sub(4).max(12)], [s.shim, s.shim.saturating_sub(10), 0, 0], v_top) },
                // OP2 hammer transient -> OP1: the crisp acoustic attack.
                // The old 48/8 flash was too shy to read as a hammer; a
                // 66..76 index (per voice, from the shimmer level) that
                // flashes and dies (level2 0) at rate2 82..88 gives the
                // attack real definition without coloring the sustain.
                roll(OperatorPatch { output_level: 95, ..op(5, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_add(34).clamp(82, 88), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(14)], [66 + s.shim.saturating_sub(38) / 3, 0, 0, 0], v_mod) }),
                // OP3 carrier 2x: second partial, proportional knee, raised
                // to stay audible; the per-voice detune widens the upper
                // structure without any inharmonic fine offset. GRAND 1's
                // recipe runs it 2 units flat against the fundamental's
                // +1 (subtle beating on the octave, no fine offset). Decays
                // +8 faster than the fundamental so the overtone never
                // outlives it. Balance via output_level, not a crushed
                // level1.
                OperatorPatch {
                    output_level: 82,
                    detune: (s.det - 2).clamp(-7, 7),
                    rate_scaling: s.krs,
                    ..op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_add(8).min(95), d2.saturating_add(6).min(97), rel.saturating_sub(2).max(14)], [74, 60, 0, 0], v_mid)
                },
                // OP4 modulator -> OP3: upper structure, fast transient too
                roll(OperatorPatch { output_level: 92, ..op(3, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_add(28).min(82), d2.saturating_sub(2).max(12), rel.max(16)], [62, 8, 0, 0], v_mod) }),
                // OP5 fundamental carrier: the body, velocity-driven bite.
                // Two-stage decay: fast D1 drops ~12..18 dB into the level2
                // sustain knee, slow D2 sings it down to level3 = 0. The
                // primary carrier runs hot (level1 96 / level2 78) for a
                // healthy single-note loudness; the +1 detune pairs with
                // OP3's -2 for the subtle octave beating.
                OperatorPatch {
                    detune: (s.det + 1).clamp(-7, 7),
                    rate_scaling: s.krs,
                    ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [96, 78, 0, 0], v_fund)
                },
                // OP6 body modulator — UI 5's fb source — -> OP5: the hammer
                // transient rides on the fundamental and the level2 sustain
                // (52) keeps the index alive through the decay.
                roll(OperatorPatch { output_level: 95, rate_scaling: s.krs, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 52, 0, 0], v_mod) }),
            ],
        },
        PianoFam::Warm22 => {
            // Felted/warm grands AND the bell-strike pianos share UI 22;
            // the strike recipes run hotter with near-zero sustain.
            let strike = s.strike;
            // Carriers track the key at 4..5 and the modulators hotter at
            // 5..6 (soft notes stay warm); the 2x/3x carriers decay +8/+14
            // faster than the fundamental and the 1x unison pair shares the
            // fundamental's decay exactly.
            let v_car = s.kvs.clamp(4, 5);
            let v_mod = s.kvs.saturating_add(1).clamp(5, 6);
            let krs23 = s.krs.clamp(2, 3);
            Patch {
                name: s.name.into(),
                group: "piano".into(),
                algorithm: 21, // UI 22
                feedback: s.fb,
                lfo_speed: 30,
                lfo_delay: 0,
                lfo_amd: 0,
                lfo_pmd: s.pmd,
                lfo_wave: 4,
                volume: s.vol,
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 carrier: fundamental (or strike tone), two-stage
                    // knee at level2; no KLS roll-off on carriers. The warm
                    // recipe detunes it (uni: -2, room -3) so OP5 (+3)
                    // forms a true unison pair around the pitch. The primary
                    // carrier runs hot (level1 96, level2 76..78) for a
                    // healthy single-note loudness.
                    OperatorPatch { detune: s.uni, rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [96, if strike { 76 } else { 78 }, 0, 0], v_car) },
                    // OP2 tine/strike modulator -> OP1: the warm recipe keeps
                    // an audible level2 sustain (ml2) so the body stays
                    // modulated through the decay; the strike recipe keeps
                    // its fast, dead transient (ml2 8). The min() guard keeps
                    // the decay a genuine decay — level2 above level1 would
                    // make the "decay" segment climb (the old FELT GRAND
                    // recipe had exactly that inversion: 46 -> 52).
                    roll(OperatorPatch { output_level: 95, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(if strike { 8 } else { 5 }).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, s.ml2.min(s.ml), 0, 0], v_mod) }),
                    // OP3 carrier: 2x fine 37 for strike inharmonicity, plain
                    // 2x warm; per-voice level (up3), decays +8 faster than
                    // the fundamental. Balance via output_level, not a
                    // crushed level1.
                    OperatorPatch { output_level: 88, rate_scaling: krs23, ..op(2, if strike { 37 } else { 0 }, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_add(8).min(95), d2.saturating_add(6).min(97), rel.saturating_sub(2).max(12)], [s.up3, s.up3.saturating_sub(7), 0, 0], v_car) },
                    // OP4 carrier 3x (fine 90 = 3.9x when striking): per-voice
                    // level (up4), decays +14 faster than the fundamental.
                    // FELT GRAND repurposes this quiet 3x slot as the wooden
                    // hammer thump: a fixed-frequency 110 Hz carrier with a
                    // fast, dead envelope — a pitch-independent woody knock
                    // under every strike, no matter which key is held.
                    if s.name == "FELT GRAND" && !strike {
                        OperatorPatch {
                            output_level: 90,
                            fixed_freq_hz: 110.0,
                            ..op(1, 0, W_SINE, [s.att.saturating_add(8).min(99), 64, 44, s.dec.saturating_sub(6).max(20)], [52, 0, 0, 0], v_car)
                        }
                    } else {
                        OperatorPatch { output_level: 90, rate_scaling: krs23, ..op(3, if strike { 90 } else { 0 }, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_add(14).min(95), d2.saturating_add(10).min(97), rel.saturating_sub(4).max(10)], [s.up4, s.up4.saturating_sub(7), 0, 0], v_car) }
                    },
                    // OP5 unison body carrier: the warm recipe runs a true
                    // detuned unison (1x, detune +3, hot levels) alongside
                    // OP1 (uni) and mirrors its decay exactly; the strike
                    // recipe keeps its 1.41x beating partial. The warm
                    // unison is a primary carrier too: hot 92/74.
                    OperatorPatch {
                        detune: if strike { 0 } else { 3 },
                        rate_scaling: s.krs,
                        ..op(
                            1,
                            if strike { 41 } else { 0 },
                            W_SINE,
                            [s.att.saturating_add(10).min(99), s.dec, d2, rel.saturating_sub(6).max(8)],
                            if strike { [34, 27, 0, 0] } else { [92, 74, 0, 0] },
                            v_car
                        )
                    },
                    // OP6 -> OP3/OP4/OP5 (the shared modulator) and the
                    // feedback source. The strike voices keep their hot
                    // inharmonic 7.3x flash. The warm recipe used to run a
                    // 5x modulator at level1 44 / level2 5 — far too weak to
                    // modulate: OP3..OP5 came out as raw sines. Now a
                    // 68..78 index holding 34..46 through the decay, on an
                    // integer 2x/3x ratio (harmonic sidebands on every
                    // carrier), gives them real warm FM harmonic body. The
                    // voice's primary-modulator character (ml) picks the
                    // ratio and the index; the modulator-only KLS (hinge 45,
                    // -EXP 24) tames the top register without touching
                    // carrier volume.
                    if strike {
                        roll(op(7, 30, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(14)], [58, 6, 0, 0], v_mod))
                    } else {
                        let o6 = op(
                            if s.ml >= 60 { 3 } else { 2 },
                            0,
                            W_SINE,
                            [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(14)],
                            [68 + s.ml.saturating_sub(46) / 2, 34 + (s.ml.saturating_sub(46) * 12) / 20, 0, 0],
                            v_mod,
                        );
                        kls(o6, 45, 0, 24, 0, 1)
                    }
                ],
            }
        }
        PianoFam::Upright2 => Patch {
            name: s.name.into(),
            group: "piano".into(),
            algorithm: 1, // UI 2
            feedback: s.fb,
            lfo_speed: 28,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: s.pmd,
            lfo_wave: 4,
            volume: s.vol,
            osc_key_sync: true,
            reverb_mix: 0,
            reverb_decay: 55,
            reverb_damp: 45,
            chorus_mix: 0,
            peg_rates: [99, 99, 99, 99],
            peg_levels: [50, 50, 50, 50],
            operators: [
                // OP1 carrier: fundamental, two-stage knee; no carrier roll-off.
                // The primary carrier runs hot (94/76) for a healthy
                // single-note loudness.
                OperatorPatch { rate_scaling: s.krs.saturating_add(1).min(7), ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [94, 76, 0, 0], s.kvs) },
                // OP2 hammer modulator with feedback: the bite — the level2
                // sustain keeps the upright modulated through the decay
                roll(OperatorPatch { output_level: 95, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 46, 0, 0], s.kvs.saturating_add(1).min(7)) }),
                // OP3 carrier 2x, proportional knee; velocity-tracked like
                // the fundamental so soft hits stay full-bodied. Balance via
                // output_level, not a crushed level1.
                OperatorPatch { output_level: 85, rate_scaling: s.krs.clamp(2, 3), ..op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_add(6).min(95), d2.saturating_add(4).min(97), rel.saturating_sub(2).max(12)], [48, 41, 0, 0], s.kvs.clamp(4, 5)) },
                // OP4 modulator -> OP3: 4x upper structure
                roll(OperatorPatch { output_level: 92, ..op(4, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [56, 6, 0, 0], 0) }),
                // OP5 modulator -> OP4: plain 2x shimmer (integer ratio)
                roll(OperatorPatch { output_level: 92, ..op(2, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [40, 4, 0, 0], 0) }),
                // OP6 modulator -> OP5: the upright's wooden hammer thump —
                // a fixed-frequency 110 Hz oscillator with a fast, dead
                // envelope riding the modulation chain, so every strike
                // carries a pitch-independent woody knock regardless of the
                // keyed note (the old 7x glassy-top partial is gone: the
                // thump IS the upright's character now).
                roll(OperatorPatch { output_level: 92, fixed_freq_hz: 110.0, ..op(1, 0, W_SINE, [s.att.saturating_add(12).min(99), 68, 48, rel.max(14)], [48, 0, 0, 0], 0) }),
            ],
        },
        PianoFam::Cp7 => Patch {
            name: s.name.into(),
            group: "piano".into(),
            algorithm: 6, // UI 7
            feedback: s.fb,
            lfo_speed: 32,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: s.pmd,
            lfo_wave: 4,
            volume: s.vol,
            osc_key_sync: true,
            reverb_mix: 0,
            reverb_decay: 55,
            reverb_damp: 45,
            chorus_mix: 0,
            peg_rates: [99, 99, 99, 99],
            peg_levels: [50, 50, 50, 50],
            operators: [
                // OP1 carrier: tine fundamental, two-stage knee; no carrier
                // roll-off (the KLS belongs to the modulators only). The
                // primary carrier runs hot (96/78) for a healthy single-note
                // loudness.
                OperatorPatch { rate_scaling: s.krs.saturating_add(1).min(7), ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [96, 78, 0, 0], s.kvs) },
                // OP2 tine modulator: hot CP-80 ratio
                roll(OperatorPatch { output_level: 95, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 11, 0, 0], s.kvs.saturating_add(1).min(7)) }),
                // OP3 carrier 4x: metallic upper, proportional knee; decays
                // faster than the tine fundamental and stays velocity-tracked.
                // Balance via output_level, not a crushed level1.
                OperatorPatch { output_level: 85, rate_scaling: s.krs.clamp(2, 3), ..op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_add(8).min(95), d2.saturating_add(6).min(97), rel.saturating_sub(2).max(12)], [54, 47, 0, 0], s.kvs.clamp(4, 5)) },
                // OP4 modulator -> OP3: inharmonic clang
                roll(OperatorPatch { output_level: 92, ..op(6, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [64, 7, 0, 0], 0) }),
                // OP5 modulator -> OP3: 9x shimmer
                roll(OperatorPatch { output_level: 92, ..op(9, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [52, 6, 0, 0], 0) }),
                // OP6 modulator -> OP5, feedback source: top glass
                roll(OperatorPatch { output_level: 92, ..op(11, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(2).max(8), rel.max(12)], [56, 6, 0, 0], 0) }),
            ],
        },
    }
}

fn piano_bank() -> Vec<Patch> {
    const SPECS: [PianoSpec; 26] = [
        // UI 5 grand family: integer modulator ratios only (1x warm body,
        // 2x concert brightness, 3x bright bite), per-voice feedback (2..5),
        // UI 5 carrier detune (-3..+3 unison width) and shimmer level. The
        // felted/dream members keep their slow attacks.
        PianoSpec { name: "GRAND 1", fam: PianoFam::Grand5, mc: 2, mf: 0, ml: 78, att: 88, dec: 48, fb: 3, det: 0, shim: 44, krs: 3, kls_rd: 20, kls_rc: 1, kbp: 45, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 80, strike: false },
        PianoSpec { name: "GRAND 2", fam: PianoFam::Grand5, mc: 1, mf: 0, ml: 74, att: 86, dec: 44, fb: 2, det: -2, shim: 40, krs: 3, kls_rd: 18, kls_rc: 1, kbp: 45, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "GRAND 3", fam: PianoFam::Grand5, mc: 3, mf: 0, ml: 82, att: 90, dec: 52, fb: 4, det: 2, shim: 50, krs: 4, kls_rd: 24, kls_rc: 1, kbp: 45, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 6, vol: 82, strike: false },
        PianoSpec { name: "WARM GRAND", fam: PianoFam::Warm22, mc: 1, mf: 0, ml: 62, att: 86, dec: 40, fb: 3, det: 0, shim: 0, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 52, up3: 46, up4: 40, uni: -2, kvs: 4, vol: 76, strike: false },
        PianoSpec { name: "BRIGHT GRAND", fam: PianoFam::Grand5, mc: 3, mf: 0, ml: 88, att: 92, dec: 54, fb: 5, det: 3, shim: 62, krs: 4, kls_rd: 30, kls_rc: 1, kbp: 43, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 6, vol: 84, strike: false },
        PianoSpec { name: "FELT GRAND", fam: PianoFam::Warm22, mc: 1, mf: 0, ml: 48, att: 64, dec: 36, fb: 2, det: 0, shim: 0, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 26, up3: 28, up4: 20, uni: -2, kvs: 3, vol: 72, strike: false },
        PianoSpec { name: "ROOM GRAND", fam: PianoFam::Warm22, mc: 2, mf: 0, ml: 64, att: 86, dec: 38, fb: 3, det: 0, shim: 0, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 52, up3: 46, up4: 40, uni: -3, kvs: 4, vol: 74, strike: false },
        PianoSpec { name: "CINEMATIC PIANO", fam: PianoFam::Warm22, mc: 2, mf: 0, ml: 66, att: 88, dec: 34, fb: 4, det: 0, shim: 0, krs: 2, kls_rd: 24, kls_rc: 1, kbp: 45, pmd: 2, ml2: 52, up3: 46, up4: 40, uni: -2, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "DARK PIANO", fam: PianoFam::Warm22, mc: 1, mf: 0, ml: 50, att: 82, dec: 42, fb: 1, det: 0, shim: 0, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 36, up3: 30, up4: 22, uni: -2, kvs: 3, vol: 74, strike: false },
        PianoSpec { name: "SHIMMER PIANO", fam: PianoFam::Grand5, mc: 2, mf: 0, ml: 84, att: 90, dec: 46, fb: 4, det: -3, shim: 66, krs: 4, kls_rd: 26, kls_rc: 1, kbp: 43, pmd: 2, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 78, strike: false },
        // UI 2 uprights: 3x bright bite (muted runs a darker 2x)
        PianoSpec { name: "UPRIGHT 1", fam: PianoFam::Upright2, mc: 3, mf: 0, ml: 80, att: 88, dec: 60, fb: 4, det: 0, shim: 0, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 2, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 4, vol: 74, strike: false },
        PianoSpec { name: "UPRIGHT 2", fam: PianoFam::Upright2, mc: 3, mf: 0, ml: 76, att: 86, dec: 64, fb: 4, det: 0, shim: 0, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 2, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 4, vol: 72, strike: false },
        PianoSpec { name: "UPRIGHT WARM", fam: PianoFam::Warm22, mc: 1, mf: 0, ml: 60, att: 86, dec: 36, fb: 2, det: 0, shim: 0, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 52, up3: 46, up4: 40, uni: -2, kvs: 3, vol: 72, strike: false },
        PianoSpec { name: "FELT UPRIGHT", fam: PianoFam::Warm22, mc: 1, mf: 0, ml: 54, att: 64, dec: 30, fb: 2, det: 0, shim: 0, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 52, up3: 46, up4: 40, uni: -2, kvs: 3, vol: 70, strike: false },
        PianoSpec { name: "STUDIO UPRIGHT", fam: PianoFam::Upright2, mc: 3, mf: 0, ml: 82, att: 90, dec: 58, fb: 4, det: 0, shim: 0, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 2, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 76, strike: false },
        PianoSpec { name: "MUTED UPRIGHT", fam: PianoFam::Upright2, mc: 2, mf: 0, ml: 74, att: 86, dec: 68, fb: 3, det: 0, shim: 0, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 2, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 3, vol: 70, strike: false },
        // UI 7 metallic family: fractional tine ratios are reserved for
        // PREPARED and SPARKLE; HYBRID stays on an integer 4x tine.
        PianoSpec { name: "PREPARED PIANO", fam: PianoFam::Cp7, mc: 7, mf: 37, ml: 84, att: 74, dec: 44, fb: 4, det: 0, shim: 0, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 3, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "HYBRID PIANO", fam: PianoFam::Cp7, mc: 4, mf: 0, ml: 80, att: 88, dec: 48, fb: 4, det: 0, shim: 0, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 3, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 78, strike: false },
        // UI 22 strike family: the only voices allowed inharmonic carrier
        // ratios (1.41x/2.37x/3.9x) and near-zero sustain.
        PianoSpec { name: "BELL PIANO", fam: PianoFam::Warm22, mc: 14, mf: 0, ml: 86, att: 80, dec: 50, fb: 4, det: 0, shim: 0, krs: 4, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 8, up3: 46, up4: 38, uni: 0, kvs: 6, vol: 80, strike: true },
        PianoSpec { name: "GLITTER PIANO", fam: PianoFam::Warm22, mc: 5, mf: 0, ml: 90, att: 78, dec: 48, fb: 4, det: 0, shim: 0, krs: 4, kls_rd: 36, kls_rc: 0, kbp: 43, pmd: 0, ml2: 8, up3: 46, up4: 38, uni: 0, kvs: 6, vol: 80, strike: true },
        PianoSpec { name: "TOY PIANO", fam: PianoFam::Warm22, mc: 5, mf: 0, ml: 84, att: 82, dec: 40, fb: 4, det: 0, shim: 0, krs: 4, kls_rd: 30, kls_rc: 0, kbp: 43, pmd: 0, ml2: 8, up3: 46, up4: 38, uni: 0, kvs: 6, vol: 76, strike: true },
        // Back to the grand family for the tail names (all integer ratios)
        PianoSpec { name: "SALOON PIANO", fam: PianoFam::Grand5, mc: 3, mf: 0, ml: 76, att: 88, dec: 42, fb: 4, det: 2, shim: 48, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 4, vol: 74, strike: false },
        PianoSpec { name: "HALL PIANO", fam: PianoFam::Grand5, mc: 2, mf: 0, ml: 80, att: 88, dec: 40, fb: 3, det: 0, shim: 50, krs: 3, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 5, vol: 78, strike: false },
        PianoSpec { name: "LOW GRAND", fam: PianoFam::Grand5, mc: 1, mf: 0, ml: 74, att: 86, dec: 46, fb: 2, det: -2, shim: 38, krs: 2, kls_rd: 0, kls_rc: 0, kbp: 43, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 4, vol: 76, strike: false },
        PianoSpec { name: "SPARKLE GRAND", fam: PianoFam::Cp7, mc: 2, mf: 84, ml: 88, att: 74, dec: 48, fb: 4, det: 0, shim: 0, krs: 4, kls_rd: 34, kls_rc: 0, kbp: 43, pmd: 3, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 6, vol: 80, strike: false },
        PianoSpec { name: "DREAM PIANO", fam: PianoFam::Grand5, mc: 2, mf: 0, ml: 78, att: 68, dec: 52, fb: 3, det: -2, shim: 42, krs: 2, kls_rd: 22, kls_rc: 1, kbp: 43, pmd: 0, ml2: 0, up3: 0, up4: 0, uni: 0, kvs: 4, vol: 74, strike: false },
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
    /// Modulator waveform: sine for classic tines, square for buzzy clav
    /// and Wurlitzer reed voices.
    mw: u8,
    att: u8,
    dec: u8,
    /// Suitcase/tine family member: runs the hotter, shorter recipe.
    suitcase: bool,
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
    // Stage 2 of the two-stage decay must stay genuinely slow so the sustain
    // knee (level2 56..70) is still ringing at 350..450 ms even for the fast
    // 68..80 rate2 members — cap it instead of tracking dec.
    let d2 = s.dec.saturating_sub(16).min(32).max(12);
    let rel = s.dec.saturating_sub(8).max(14);
    let roll = |o: OperatorPatch| roll_or(o, s.kls_rd, s.kls_rc);
    match s.fam {
        EpFam::Tine5 => {
            // UI 5 tine stack, rewired per the audit: OP5 is the fundamental
            // carrier, OP6 the tine feedback modulator (the algorithm's fb
            // source), OP1/OP2 the shimmer pair. Carriers never carry the KLS
            // roll-off — it lands on the modulators only, so the top register
            // tames in brightness without losing volume.
            let suitcase = s.suitcase;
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 shimmer carrier: glass partial (OP2 drives it)
                    op(4, 0, W_SINE, [s.att.saturating_add(10).min(99), s.dec.saturating_sub(10).max(12), d2.saturating_sub(6).max(8), rel.saturating_sub(4).max(10)], [if suitcase { 40 } else { 34 }, if suitcase { 33 } else { 27 }, 0, 0], 0),
                    // OP2 shimmer modulator -> OP1
                    roll(op(5, 0, W_SINE, [s.att.saturating_add(12).min(99), s.dec.saturating_sub(6).max(12), d2.saturating_sub(4).max(8), rel.saturating_sub(2).max(12)], [if suitcase { 54 } else { 46 }, 12, 0, 0], 0)),
                    // OP3 carrier 2x: second tine partial, proportional knee
                    op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [if suitcase { 56 } else { 50 }, if suitcase { 49 } else { 43 }, 0, 0], 0),
                    // OP4 modulator -> OP3: upper structure
                    roll(op(3, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(2).max(10), rel.max(14)], [if suitcase { 66 } else { 58 }, 14, 0, 0], 0)),
                    // OP5 fundamental carrier: tine body, tremolo-sensitive,
                    // two-stage decay into the sustain knee
                    OperatorPatch { rate_scaling: s.krs, ams: if s.amd > 0 { 2 } else { 0 }, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [if suitcase { 78 } else { 76 }, if suitcase { 64 } else { 62 }, 0, 0], s.kvs) },
                    // OP6 tine feedback modulator (fb source) -> OP5: the bell
                    roll(OperatorPatch { rate_scaling: s.krs, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, if suitcase { 8 } else { 10 }, 0, 0], s.kvs.saturating_add(1).min(7)) }),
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 carrier: reed fundamental, two-stage knee; the square
                    // reed buzz comes from the OP2 feedback modulator
                    OperatorPatch { rate_scaling: s.krs, ..op(1, 0, s.mw, [s.att, s.dec, d2, rel], [76, 62, 0, 0], s.kvs) },
                    roll(op(s.mc, s.mf, s.mw, [s.att.saturating_add(4).min(99), s.dec.saturating_add(6).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 9, 0, 0], s.kvs.saturating_add(1).min(7))),
                    op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [48, 41, 0, 0], 0),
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 carrier: clav fundamental, two-stage knee
                    OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [77, 63, 0, 0], s.kvs) },
                    roll(op(s.mc, s.mf, W_SQUARE, [s.att.saturating_add(3).min(99), s.dec.saturating_add(5).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 9, 0, 0], s.kvs.saturating_add(1).min(7))),
                    op(2, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [50, 43, 0, 0], 0),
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 carrier: quill fundamental, two-stage knee
                    OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [78, 64, 0, 0], s.kvs) },
                    roll(op(s.mc, s.mf, W_SINE, [s.att.saturating_add(3).min(99), s.dec.saturating_add(5).min(99), d2, rel.saturating_add(2).min(99)], [s.ml, 8, 0, 0], s.kvs.saturating_add(1).min(7))),
                    op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(4).max(10), rel.saturating_sub(2).max(12)], [56, 49, 0, 0], 0),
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 carrier (UI 16's only carrier): two-stage knee
                    OperatorPatch { rate_scaling: s.krs, ..op(1, 0, W_SINE, [s.att, s.dec, d2, rel], [77, 63, 0, 0], s.kvs) },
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
        EpSpec { name: "CHORUS E.PIANO", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 80, mw: 1, att: 74, dec: 40, suitcase: false, amd: 12, pmd: 4, speed: 30, delay: 8, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76 },
        EpSpec { name: "TREMOLO E.PIANO", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 78, mw: 1, att: 72, dec: 38, suitcase: false, amd: 20, pmd: 0, speed: 42, delay: 0, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 74 },
        EpSpec { name: "WARM E.PIANO", fam: EpFam::Tine5, mc: 3, mf: 20, ml: 74, mw: 1, att: 70, dec: 44, suitcase: false, amd: 0, pmd: 5, speed: 26, delay: 12, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74 },
        EpSpec { name: "BELL E.PIANO", fam: EpFam::Wurl2, mc: 14, mf: 0, ml: 86, mw: 34, att: 78, dec: 36, suitcase: false, amd: 0, pmd: 3, speed: 28, delay: 6, fb: 4, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78 },
        EpSpec { name: "TWANG E.PIANO", fam: EpFam::Tine5, mc: 5, mf: 0, ml: 84, mw: 1, att: 76, dec: 34, suitcase: true, amd: 8, pmd: 6, speed: 34, delay: 4, fb: 4, krs: 4, kls_rd: 24, kls_rc: 1, kvs: 6, vol: 78 },
        EpSpec { name: "CLAVINET", fam: EpFam::Clav1, mc: 2, mf: 0, ml: 88, mw: 1, att: 82, dec: 74, suitcase: false, amd: 0, pmd: 0, speed: 30, delay: 0, fb: 5, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 6, vol: 76 },
        EpSpec { name: "SUITCASE EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 82, mw: 1, att: 76, dec: 74, suitcase: true, amd: 10, pmd: 3, speed: 32, delay: 6, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 96 },
        EpSpec { name: "SWEEP EP", fam: EpFam::Tine5, mc: 3, mf: 30, ml: 84, mw: 1, att: 74, dec: 30, suitcase: true, amd: 6, pmd: 8, speed: 36, delay: 10, fb: 4, krs: 4, kls_rd: 26, kls_rc: 1, kvs: 5, vol: 76 },
        EpSpec { name: "FUNK EP", fam: EpFam::Wurl2, mc: 2, mf: 50, ml: 84, mw: 34, att: 80, dec: 72, suitcase: false, amd: 0, pmd: 2, speed: 30, delay: 0, fb: 6, krs: 5, kls_rd: 0, kls_rc: 0, kvs: 7, vol: 76 },
        EpSpec { name: "SOFT EP", fam: EpFam::Tine5, mc: 3, mf: 20, ml: 74, mw: 1, att: 68, dec: 44, suitcase: false, amd: 0, pmd: 4, speed: 24, delay: 16, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "HARPSICHORD", fam: EpFam::Hps7, mc: 2, mf: 0, ml: 90, mw: 1, att: 84, dec: 74, suitcase: false, amd: 0, pmd: 0, speed: 30, delay: 0, fb: 4, krs: 5, kls_rd: 30, kls_rc: 0, kvs: 6, vol: 76 },
        EpSpec { name: "VELVET EP", fam: EpFam::Tine5, mc: 3, mf: 0, ml: 74, mw: 1, att: 66, dec: 42, suitcase: false, amd: 0, pmd: 5, speed: 22, delay: 20, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "CRYSTAL EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 86, mw: 1, att: 74, dec: 30, suitcase: true, amd: 4, pmd: 6, speed: 30, delay: 12, fb: 4, krs: 4, kls_rd: 28, kls_rc: 1, kvs: 5, vol: 76 },
        EpSpec { name: "MIDNIGHT EP", fam: EpFam::Tine5, mc: 2, mf: 71, ml: 78, mw: 1, att: 68, dec: 38, suitcase: false, amd: 0, pmd: 7, speed: 24, delay: 18, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "SUNBURST EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 88, mw: 1, att: 76, dec: 30, suitcase: true, amd: 8, pmd: 5, speed: 34, delay: 8, fb: 4, krs: 4, kls_rd: 30, kls_rc: 1, kvs: 6, vol: 78 },
        EpSpec { name: "COSMIC EP", fam: EpFam::Tower16, mc: 3, mf: 0, ml: 82, mw: 1, att: 70, dec: 44, suitcase: false, amd: 0, pmd: 10, speed: 26, delay: 24, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 74 },
        EpSpec { name: "ROYAL EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 82, mw: 1, att: 74, dec: 40, suitcase: false, amd: 0, pmd: 6, speed: 28, delay: 14, fb: 3, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76 },
        EpSpec { name: "SILVER EP", fam: EpFam::Tine5, mc: 3, mf: 30, ml: 80, mw: 1, att: 72, dec: 36, suitcase: false, amd: 6, pmd: 4, speed: 32, delay: 10, fb: 3, krs: 4, kls_rd: 22, kls_rc: 1, kvs: 5, vol: 74 },
        EpSpec { name: "DARK EP", fam: EpFam::Tine5, mc: 2, mf: 71, ml: 74, mw: 1, att: 66, dec: 40, suitcase: false, amd: 0, pmd: 5, speed: 22, delay: 20, fb: 2, krs: 2, kls_rd: 0, kls_rc: 0, kvs: 4, vol: 72 },
        EpSpec { name: "BRIGHT EP", fam: EpFam::Tine5, mc: 3, mf: 50, ml: 90, mw: 1, att: 78, dec: 30, suitcase: true, amd: 6, pmd: 5, speed: 36, delay: 6, fb: 4, krs: 5, kls_rd: 32, kls_rc: 0, kvs: 6, vol: 78 },
        EpSpec { name: "FAT EP", fam: EpFam::Tine5, mc: 3, mf: 20, ml: 86, mw: 1, att: 76, dec: 36, suitcase: false, amd: 0, pmd: 8, speed: 28, delay: 12, fb: 4, krs: 4, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 78 },
        EpSpec { name: "CHIME EP", fam: EpFam::Tine5, mc: 7, mf: 0, ml: 88, mw: 1, att: 78, dec: 30, suitcase: true, amd: 4, pmd: 4, speed: 32, delay: 8, fb: 4, krs: 5, kls_rd: 30, kls_rc: 0, kvs: 6, vol: 76 },
        EpSpec { name: "GLASS EP", fam: EpFam::Tine5, mc: 5, mf: 30, ml: 92, mw: 1, att: 78, dec: 28, suitcase: true, amd: 0, pmd: 6, speed: 30, delay: 10, fb: 5, krs: 5, kls_rd: 36, kls_rc: 0, kvs: 6, vol: 78 },
        EpSpec { name: "WOBBLE EP", fam: EpFam::Tower16, mc: 3, mf: 0, ml: 84, mw: 1, att: 72, dec: 38, suitcase: false, amd: 14, pmd: 12, speed: 44, delay: 6, fb: 4, krs: 3, kls_rd: 0, kls_rc: 0, kvs: 5, vol: 76 },
        EpSpec { name: "TOWER EP", fam: EpFam::Tower16, mc: 2, mf: 0, ml: 86, mw: 1, att: 74, dec: 42, suitcase: false, amd: 0, pmd: 8, speed: 28, delay: 16, fb: 4, krs: 4, kls_rd: 26, kls_rc: 1, kvs: 5, vol: 78 },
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
        OrganSpec { name: "CHURCH ORGAN", fam: OrganFam::Pipe24, l16: 71, l8: 77, l4: 63, l267: 53, l2: 43, det: 1, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 82, rel: 58, vol: 74, hot: 60 },
        OrganSpec { name: "CATHEDRAL ORGAN", fam: OrganFam::Pipe24, l16: 77, l8: 80, l4: 66, l267: 56, l2: 46, det: 1, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 80, rel: 62, vol: 78, hot: 64 },
        OrganSpec { name: "PIPED ORGAN", fam: OrganFam::Pipe24, l16: 68, l8: 74, l4: 60, l267: 50, l2: 40, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 78, rel: 60, vol: 72, hot: 58 },
        OrganSpec { name: "GREAT ORGAN", fam: OrganFam::Pipe24, l16: 60, l8: 72, l4: 58, l267: 48, l2: 38, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 80, rel: 56, vol: 70, hot: 56 },
        OrganSpec { name: "CHOIR ORGAN", fam: OrganFam::Pipe24, l16: 40, l8: 68, l4: 62, l267: 52, l2: 42, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 54, vol: 68, hot: 54 },
        OrganSpec { name: "PEDAL ORGAN", fam: OrganFam::Pipe24, l16: 77, l8: 60, l4: 40, l267: 20, l2: 10, det: 0, kvs: 2, amd: 0, pmd: 0, speed: 22, att: 84, rel: 60, vol: 72, hot: 44 },
        OrganSpec { name: "SWELL ORGAN", fam: OrganFam::Pipe24, l16: 55, l8: 70, l4: 64, l267: 54, l2: 44, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 72, rel: 52, vol: 68, hot: 52 },
        // Tonewheel Leslie family (UI 31)
        OrganSpec { name: "ROTO ORGAN", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 8, speed: 30, att: 78, rel: 54, vol: 70, hot: 56 },
        OrganSpec { name: "ROTO FAST", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 10, speed: 55, att: 78, rel: 50, vol: 70, hot: 58 },
        OrganSpec { name: "ROTO SLOW", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 58, l267: 48, l2: 38, det: 1, kvs: 3, amd: 0, pmd: 6, speed: 18, att: 78, rel: 56, vol: 70, hot: 54 },
        OrganSpec { name: "JAZZ ORGAN", fam: OrganFam::Tone31, l16: 40, l8: 70, l4: 55, l267: 45, l2: 35, det: 1, kvs: 4, amd: 0, pmd: 6, speed: 32, att: 82, rel: 50, vol: 68, hot: 60 },
        OrganSpec { name: "GOSPEL ORGAN", fam: OrganFam::Tone31, l16: 65, l8: 78, l4: 66, l267: 56, l2: 46, det: 1, kvs: 5, amd: 0, pmd: 4, speed: 28, att: 84, rel: 54, vol: 74, hot: 62 },
        // Overdrive family (UI 18)
        OrganSpec { name: "BLUES ORGAN", fam: OrganFam::Drive18, l16: 45, l8: 68, l4: 52, l267: 42, l2: 32, det: 1, kvs: 4, amd: 0, pmd: 0, speed: 36, att: 82, rel: 48, vol: 66, hot: 82 },
        OrganSpec { name: "SOUL ORGAN", fam: OrganFam::Drive18, l16: 50, l8: 72, l4: 58, l267: 48, l2: 38, det: 0, kvs: 4, amd: 14, pmd: 0, speed: 40, att: 80, rel: 48, vol: 70, hot: 84 },
        // Tonewheel again
        OrganSpec { name: "COMBO ORGAN", fam: OrganFam::Tone31, l16: 42, l8: 66, l4: 54, l267: 44, l2: 34, det: 1, kvs: 3, amd: 0, pmd: 5, speed: 30, att: 80, rel: 50, vol: 66, hot: 56 },
        OrganSpec { name: "DRAWBAR 880", fam: OrganFam::Tone31, l16: 70, l8: 70, l4: 60, l267: 50, l2: 40, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 80, rel: 56, vol: 72, hot: 58 },
        // Overdrive
        OrganSpec { name: "FAT ORGAN", fam: OrganFam::Drive18, l16: 77, l8: 77, l4: 66, l267: 56, l2: 46, det: 2, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 78, rel: 58, vol: 76, hot: 86 },
        // Transistor additive (UI 32)
        OrganSpec { name: "SMALL ORGAN", fam: OrganFam::Trans32, l16: 20, l8: 58, l4: 50, l267: 40, l2: 30, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 26, att: 80, rel: 48, vol: 62, hot: 0 },
        OrganSpec { name: "PRACTICE ORGAN", fam: OrganFam::Trans32, l16: 30, l8: 62, l4: 52, l267: 42, l2: 32, det: 0, kvs: 2, amd: 0, pmd: 0, speed: 26, att: 80, rel: 48, vol: 64, hot: 0 },
        // Tonewheel effects
        OrganSpec { name: "CHORUS ORGAN", fam: OrganFam::Tone31, l16: 45, l8: 68, l4: 60, l267: 50, l2: 40, det: 2, kvs: 3, amd: 4, pmd: 4, speed: 26, att: 76, rel: 52, vol: 68, hot: 56 },
        OrganSpec { name: "TREMOLO ORGAN", fam: OrganFam::Tone31, l16: 50, l8: 66, l4: 56, l267: 46, l2: 36, det: 0, kvs: 3, amd: 20, pmd: 0, speed: 45, att: 78, rel: 48, vol: 68, hot: 58 },
        OrganSpec { name: "SPIN ORGAN", fam: OrganFam::Tone31, l16: 48, l8: 64, l4: 56, l267: 46, l2: 36, det: 1, kvs: 3, amd: 10, pmd: 12, speed: 42, att: 78, rel: 50, vol: 68, hot: 60 },
        // Pipe tail
        OrganSpec { name: "BAROQUE ORGAN", fam: OrganFam::Pipe24, l16: 62, l8: 70, l4: 58, l267: 48, l2: 38, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 58, vol: 70, hot: 56 },
        OrganSpec { name: "SYMPHONIC ORGAN", fam: OrganFam::Pipe24, l16: 72, l8: 76, l4: 64, l267: 54, l2: 44, det: 1, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 60, vol: 74, hot: 62 },
        OrganSpec { name: "FLUTE ORGAN", fam: OrganFam::Pipe24, l16: 25, l8: 55, l4: 62, l267: 52, l2: 42, det: 0, kvs: 3, amd: 0, pmd: 0, speed: 22, att: 76, rel: 52, vol: 66, hot: 50 },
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // Hot carrier: the pluck must stay audible through the
                    // whole early window even with the very fast rate2.
                    OperatorPatch { rate_scaling: 3, ..op(1, 0, W_SINE, [s.att, s.dec, d2, 26], [86, 4, 0, 0], 3) },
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
        StringSpec { name: "WARM STRINGS", fam: StrFam::Sect19, att: 35, dec: 30, bright: 62, sus: 59, pmd: 6, amd: 0, speed: 28, delay: 15, det: 3, vol: 72 },
        StringSpec { name: "SYNTH STRINGS", fam: StrFam::Saw24, att: 30, dec: 28, bright: 76, sus: 61, pmd: 8, amd: 0, speed: 30, delay: 12, det: 4, vol: 74 },
        StringSpec { name: "FULL STRINGS", fam: StrFam::Sect19, att: 32, dec: 29, bright: 66, sus: 60, pmd: 5, amd: 0, speed: 26, delay: 18, det: 3, vol: 74 },
        StringSpec { name: "CHAMBER STRINGS", fam: StrFam::Sect19, att: 38, dec: 31, bright: 58, sus: 57, pmd: 4, amd: 0, speed: 24, delay: 20, det: 2, vol: 70 },
        StringSpec { name: "SOLO VIOLIN", fam: StrFam::Solo1, att: 40, dec: 30, bright: 80, sus: 58, pmd: 9, amd: 0, speed: 32, delay: 10, det: 2, vol: 72 },
        StringSpec { name: "SOLO CELLO", fam: StrFam::Solo1, att: 42, dec: 32, bright: 74, sus: 56, pmd: 8, amd: 0, speed: 30, delay: 12, det: 2, vol: 70 },
        StringSpec { name: "VIOLIN SECTION", fam: StrFam::Sect19, att: 34, dec: 29, bright: 70, sus: 59, pmd: 6, amd: 0, speed: 28, delay: 15, det: 3, vol: 72 },
        StringSpec { name: "CELLO CHOIR", fam: StrFam::Sect19, att: 36, dec: 31, bright: 56, sus: 55, pmd: 6, amd: 0, speed: 26, delay: 18, det: 2, vol: 70 },
        StringSpec { name: "DOUBLE BASS", fam: StrFam::Tower16, att: 40, dec: 33, bright: 74, sus: 52, pmd: 4, amd: 0, speed: 22, delay: 22, det: 1, vol: 68 },
        StringSpec { name: "VIOLA", fam: StrFam::Tower16, att: 36, dec: 30, bright: 78, sus: 56, pmd: 5, amd: 0, speed: 26, delay: 18, det: 2, vol: 70 },
        StringSpec { name: "ENSEMBLE STRINGS", fam: StrFam::Sect19, att: 33, dec: 29, bright: 64, sus: 59, pmd: 6, amd: 0, speed: 27, delay: 16, det: 4, vol: 72 },
        StringSpec { name: "TREMOLO STRINGS", fam: StrFam::Trem7, att: 30, dec: 28, bright: 76, sus: 58, pmd: 0, amd: 18, speed: 50, delay: 0, det: 3, vol: 70 },
        StringSpec { name: "SUSTAINED VIOLINS", fam: StrFam::Sect19, att: 30, dec: 26, bright: 62, sus: 62, pmd: 5, amd: 0, speed: 25, delay: 20, det: 3, vol: 72 },
        StringSpec { name: "PIZZICATO", fam: StrFam::Pizz2, att: 70, dec: 78, bright: 86, sus: 8, pmd: 0, amd: 0, speed: 30, delay: 0, det: 2, vol: 84 },
        StringSpec { name: "CRYSTAL STRINGS", fam: StrFam::Saw24, att: 34, dec: 28, bright: 80, sus: 57, pmd: 10, amd: 0, speed: 30, delay: 14, det: 3, vol: 72 },
        StringSpec { name: "DARK STRINGS", fam: StrFam::Tower16, att: 36, dec: 30, bright: 66, sus: 54, pmd: 4, amd: 0, speed: 24, delay: 20, det: 2, vol: 68 },
        StringSpec { name: "BRIGHT STRINGS", fam: StrFam::Trem7, att: 32, dec: 28, bright: 82, sus: 60, pmd: 7, amd: 0, speed: 29, delay: 12, det: 3, vol: 74 },
        StringSpec { name: "WIDE STRINGS", fam: StrFam::Sect19, att: 33, dec: 29, bright: 62, sus: 58, pmd: 5, amd: 0, speed: 26, delay: 18, det: 5, vol: 72 },
        StringSpec { name: "FAT STRINGS", fam: StrFam::Sect19, att: 34, dec: 30, bright: 70, sus: 60, pmd: 6, amd: 0, speed: 27, delay: 15, det: 4, vol: 74 },
        StringSpec { name: "CINEMA STRINGS", fam: StrFam::Sect19, att: 31, dec: 28, bright: 68, sus: 60, pmd: 7, amd: 0, speed: 28, delay: 14, det: 3, vol: 74 },
        StringSpec { name: "EPIC STRINGS", fam: StrFam::Sect19, att: 28, dec: 27, bright: 74, sus: 62, pmd: 9, amd: 0, speed: 30, delay: 12, det: 4, vol: 76 },
        StringSpec { name: "STACCATO STRINGS", fam: StrFam::Pizz2, att: 62, dec: 76, bright: 84, sus: 6, pmd: 0, amd: 0, speed: 30, delay: 0, det: 2, vol: 84 },
        StringSpec { name: "SHIMMER STRINGS", fam: StrFam::Saw24, att: 32, dec: 28, bright: 84, sus: 58, pmd: 12, amd: 0, speed: 32, delay: 20, det: 4, vol: 72 },
        StringSpec { name: "ANGEL STRINGS", fam: StrFam::Saw24, att: 38, dec: 29, bright: 78, sus: 57, pmd: 12, amd: 0, speed: 26, delay: 24, det: 6, vol: 70 },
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
            // two-stage decay (stage 1 drops ~14 dB into the level2 knee,
            // stage 2 sings it down to silence), KRS snap and KLS top
            // roll-off on the MODULATORS only — the carriers keep full
            // volume so the top register stays audible.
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    // OP1 carrier: strike tone, two-stage knee at level2
                    OperatorPatch { rate_scaling: 5, ams: if s.amd > 0 { 1 } else { 0 }, ..op(1, 0, W_SINE, [s.att, s.dec, d2.saturating_sub(10).max(16), s.rel], [76, 62, 0, 0], s.kvs) },
                    // OP2 strike modulator: hot inharmonic partial, transient
                    roll(OperatorPatch { rate_scaling: 5, ..op(s.mc, s.mf, W_SINE, [s.att.saturating_add(2).min(99), s.dec.saturating_add(8).min(99), d2.saturating_sub(4).max(12), s.rel], [s.ml, 8, 0, 0], s.kvs.saturating_add(1).min(7)) }),
                    // OP3 carrier 2.4x partial, proportional knee
                    op(2, 37, W_SINE, [s.att.saturating_add(4).min(99), s.dec.saturating_sub(6).max(14), d2.saturating_sub(12).max(10), s.rel], [48, 41, 0, 0], 0),
                    // OP4 carrier 3.9x partial, proportional knee
                    op(3, 90, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(10).max(12), d2.saturating_sub(16).max(8), s.rel], [40, 33, 0, 0], 0),
                    // OP5 carrier 1.41x: beating shimmer partial, knee
                    op(1, 41, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(8).max(12), d2.saturating_sub(14).max(8), s.rel], [36, 29, 0, 0], 0),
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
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
                osc_key_sync: true,
                reverb_mix: 0,
                reverb_decay: 55,
                reverb_damp: 45,
                chorus_mix: 0,
                peg_rates: [99, 99, 99, 99],
                peg_levels: [50, 50, 50, 50],
                operators: [
                    OperatorPatch { rate_scaling: 4, ..op(1, 0, W_SINE, [s.att, s.dec, d2, s.rel], [78, s.sus.saturating_mul(7) / 10, s.sus.saturating_mul(5) / 10, 0], 6) },
                    op(2, 0, W_SINE, [s.att.saturating_add(2).min(99), s.dec.saturating_add(4).min(99), d2.saturating_sub(2).max(14), s.rel.saturating_add(2).min(99)], [s.ml, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 0], 7),
                    // OP3 carrier 2x, detuned +3 for width — tonal stab, no
                    // inharmonic partials
                    OperatorPatch { detune: 3, ..op(2, 0, W_SINE, [s.att.saturating_add(4).min(99), s.dec, d2.saturating_sub(4).max(12), s.rel], [58, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 0], 3) },
                    // OP4 carrier 4x, detuned -2
                    OperatorPatch { detune: -2, ..op(4, 0, W_SINE, [s.att.saturating_add(6).min(99), s.dec.saturating_sub(2).max(14), d2.saturating_sub(6).max(10), s.rel.saturating_sub(2).max(12)], [48, s.sus.saturating_mul(5) / 10, s.sus.saturating_mul(3) / 10, 0], 0) },
                    // OP5 carrier 1x, detuned -3: beating unison shimmer, knee
                    OperatorPatch { detune: -3, ..op(1, 0, W_SINE, [s.att.saturating_add(8).min(99), s.dec.saturating_sub(4).max(12), d2.saturating_sub(8).max(8), s.rel.saturating_sub(4).max(10)], [52, s.sus.saturating_mul(6) / 10, s.sus.saturating_mul(4) / 10, 0], 4) },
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
        SynthSpec { name: "SAW LEAD", fam: SynthFam::Fm2, w: W_SAW, mc: 1, mf: 0, ml: 84, fb: 7, ratios: [0; 5], spread: 0, att: 72, dec: 50, sus: 56, rel: 46, mat: 0, kvs: 6, pmd: 4, speed: 28, delay: 6, vol: 80, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "ACID SAW", fam: SynthFam::Fm2, w: W_SAW, mc: 2, mf: 0, ml: 88, fb: 7, ratios: [0; 5], spread: 0, att: 80, dec: 55, sus: 50, rel: 50, mat: 0, kvs: 7, pmd: 0, speed: 24, delay: 0, vol: 80, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SQUARE LEAD", fam: SynthFam::Fm2, w: W_SQUARE, mc: 1, mf: 0, ml: 80, fb: 6, ratios: [0; 5], spread: 0, att: 70, dec: 48, sus: 55, rel: 44, mat: 0, kvs: 6, pmd: 5, speed: 30, delay: 8, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "PULSE LEAD", fam: SynthFam::Fm2, w: W_PULSE, mc: 1, mf: 0, ml: 82, fb: 7, ratios: [0; 5], spread: 0, att: 72, dec: 50, sus: 54, rel: 46, mat: 0, kvs: 6, pmd: 6, speed: 26, delay: 10, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW BASS", fam: SynthFam::Fm2, w: W_SAW, mc: 1, mf: 0, ml: 78, fb: 6, ratios: [0; 5], spread: 0, att: 82, dec: 55, sus: 52, rel: 52, mat: 0, kvs: 7, pmd: 0, speed: 20, delay: 0, vol: 84, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "PULSE BASS", fam: SynthFam::Fm2, w: W_PULSE, mc: 2, mf: 0, ml: 78, fb: 6, ratios: [0; 5], spread: 0, att: 84, dec: 52, sus: 50, rel: 50, mat: 0, kvs: 7, pmd: 0, speed: 20, delay: 0, vol: 82, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Supersaw walls (UI 24, hot carriers + saw sheen modulator)
        SynthSpec { name: "SUPER SAW", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 1], spread: 4, att: 70, dec: 48, sus: 56, rel: 44, mat: 0, kvs: 0, pmd: 5, speed: 28, delay: 6, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "FAT SAW", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 2, 2], spread: 6, att: 68, dec: 46, sus: 55, rel: 42, mat: 0, kvs: 0, pmd: 6, speed: 26, delay: 8, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "WIDE SAW", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 1], spread: 7, att: 34, dec: 30, sus: 58, rel: 34, mat: 0, kvs: 0, pmd: 8, speed: 26, delay: 16, vol: 74, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW STACK", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 2, 2, 1], spread: 3, att: 66, dec: 44, sus: 54, rel: 40, mat: 0, kvs: 0, pmd: 4, speed: 30, delay: 4, vol: 78, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW STRINGS", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 1], spread: 5, att: 32, dec: 28, sus: 60, rel: 32, mat: 0, kvs: 0, pmd: 7, speed: 28, delay: 14, vol: 74, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SAW WINDS", fam: SynthFam::Super24, w: 0, mc: 0, mf: 0, ml: 0, fb: 3, ratios: [1, 1, 1, 1, 2], spread: 6, att: 36, dec: 30, sus: 60, rel: 40, mat: 0, kvs: 0, pmd: 9, speed: 26, delay: 20, vol: 74, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Saw tower brass (UI 16)
        SynthSpec { name: "SAW BRASS", fam: SynthFam::Tower16, w: W_SAW, mc: 2, mf: 0, ml: 86, fb: 5, ratios: [0; 5], spread: 0, att: 66, dec: 48, sus: 0, rel: 44, mat: 0, kvs: 0, pmd: 5, speed: 26, delay: 8, vol: 80, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Inharmonic bells and mallets (UI 22)
        SynthSpec { name: "CHIME BELLS", fam: SynthFam::Bell22, w: 0, mc: 14, mf: 0, ml: 86, fb: 5, ratios: [0; 5], spread: 0, att: 82, dec: 60, sus: 0, rel: 55, mat: 0, kvs: 6, pmd: 0, speed: 30, delay: 0, vol: 76, amd: 0, kls_rd: 34, kls_rc: 0 },
        SynthSpec { name: "TUBULAR", fam: SynthFam::Bell22, w: 0, mc: 7, mf: 0, ml: 84, fb: 5, ratios: [0; 5], spread: 0, att: 80, dec: 66, sus: 0, rel: 58, mat: 0, kvs: 6, pmd: 0, speed: 30, delay: 0, vol: 76, amd: 0, kls_rd: 30, kls_rc: 0 },
        SynthSpec { name: "GLOCKENSPIEL", fam: SynthFam::Bell22, w: 0, mc: 14, mf: 50, ml: 88, fb: 5, ratios: [0; 5], spread: 0, att: 88, dec: 52, sus: 0, rel: 50, mat: 0, kvs: 7, pmd: 0, speed: 30, delay: 0, vol: 74, amd: 0, kls_rd: 36, kls_rc: 0 },
        SynthSpec { name: "XYLOPHONE", fam: SynthFam::Bell22, w: 0, mc: 9, mf: 0, ml: 86, fb: 5, ratios: [0; 5], spread: 0, att: 90, dec: 44, sus: 0, rel: 46, mat: 0, kvs: 7, pmd: 0, speed: 30, delay: 0, vol: 74, amd: 0, kls_rd: 34, kls_rc: 0 },
        SynthSpec { name: "VIBRAPHONE", fam: SynthFam::Bell22, w: 0, mc: 5, mf: 0, ml: 82, fb: 5, ratios: [0; 5], spread: 0, att: 80, dec: 58, sus: 0, rel: 54, mat: 0, kvs: 6, pmd: 0, speed: 40, delay: 0, vol: 74, amd: 16, kls_rd: 30, kls_rc: 0 },
        // Sweep pads (UI 19, mod attack slower than carrier)
        SynthSpec { name: "WARM PAD", fam: SynthFam::Pad19, w: 0, mc: 0, mf: 0, ml: 76, fb: 2, ratios: [0; 5], spread: 0, att: 58, dec: 30, sus: 57, rel: 30, mat: 44, kvs: 0, pmd: 5, speed: 26, delay: 20, vol: 70, amd: 0, kls_rd: 0, kls_rc: 0 },
        SynthSpec { name: "SPACE PAD", fam: SynthFam::Pad19, w: 0, mc: 0, mf: 0, ml: 80, fb: 2, ratios: [0; 5], spread: 0, att: 54, dec: 30, sus: 58, rel: 30, mat: 40, kvs: 0, pmd: 14, speed: 26, delay: 30, vol: 70, amd: 0, kls_rd: 0, kls_rc: 0 },
        // Brass stab (UI 22)
        SynthSpec { name: "BRASS STAB", fam: SynthFam::Stab22, w: 0, mc: 2, mf: 0, ml: 84, fb: 5, ratios: [0; 5], spread: 0, att: 82, dec: 50, sus: 60, rel: 46, mat: 0, kvs: 0, pmd: 4, speed: 24, delay: 20, vol: 76, amd: 0, kls_rd: 0, kls_rc: 0 },
    ];
    bank.extend(SPECS.iter().map(build_synth));
    // Brass attack scoop: the first PEG stage dips two levels below
    // neutral (~ -20 cents), so every brass strike scoops up into pitch —
    // the classic lip-bend attack. The legacy BRASS 1 / BREAK FREE BRASS
    // presets carry the same scoop in their patch literals.
    for p in bank.iter_mut() {
        if matches!(p.name.as_str(), "SAW BRASS" | "BRASS STAB") {
            p.peg_levels = [48, 50, 50, 50];
        }
    }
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
    apply_fx_defaults(&mut bank);
    bank
}

/// Room reverb and stereo chorus defaults for the factory bank: the tonal
/// groups sit in a room — acoustic pianos, organs and strings get a
/// tasteful wet mix (22..=35) — and the reverb space is shaped per patch
/// character: a tight live room for ROOM GRAND, a warm dark ambience for
/// the felt/dark grands, shimmering bright halls for the cinematic voices,
/// and the deep hall (45) for HALL PIANO and CATHEDRAL ORGAN. Electric
/// pianos, synths, the SAW/PULSE basses and the clavinet stay dry (0);
/// decay and damping keep the patch defaults (55/45) everywhere else.
///
/// The chorus widens the E.Pianos that live on width (the suitcase/chorus
/// voices), the string sections and the synth pads/supersaw walls
/// (18..=38); everything else stays dry.
fn apply_fx_defaults(bank: &mut [Patch]) {
    for p in bank.iter_mut() {
        let (mix, decay, damp) = match p.name.as_str() {
            // Tight live room.
            "ROOM GRAND" => (34, 44, 38),
            // Warm, dark ambience.
            "FELT GRAND" | "DARK PIANO" => (32, 64, 72),
            // Shimmering bright halls.
            "SHIMMER PIANO" => (48, 78, 32),
            "CINEMATIC PIANO" => (50, 80, 32),
            // Deep halls.
            "HALL PIANO" | "CATHEDRAL ORGAN" => (45, 55, 45),
            _ => match p.group.as_str() {
                "piano" => (26, 55, 45),
                "organ" => (30, 55, 45),
                "strings" => (24, 55, 45),
                _ => (0, 55, 45),
            },
        };
        p.reverb_mix = mix;
        p.reverb_decay = decay;
        p.reverb_damp = damp;
        p.chorus_mix = match p.name.as_str() {
            // Suitcase/chorus E.Pianos: the classic width voices.
            "CHORUS E.PIANO" | "SUITCASE EP" | "SWEEP EP" | "SUNBURST EP"
            | "BRIGHT EP" | "CRYSTAL EP" | "CHIME EP" | "GLASS EP" | "TWANG E.PIANO" => 26,
            // Synth pads and supersaw walls.
            "WARM PAD" | "SPACE PAD" | "SUPER SAW" | "FAT SAW" | "WIDE SAW"
            | "SAW STACK" | "SAW STRINGS" | "SAW WINDS" => 30,
            _ => match p.group.as_str() {
                // The string group: subtle ensemble width across sections,
                // solos and plucks alike.
                "strings" => 22,
                _ => 0,
            },
        };
    }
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
            // Brightness on the left channel only — the interleaved stereo
            // buffer would count fake crossings at every channel swap.
            let left: Vec<f32> = buf.chunks(2).map(|f| f[0]).collect();
            measured.push((p.name.clone(), p.group.clone(), mono_zcr(&left), peak));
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

    // ───────────────────────── sound-design QA suite ─────────────────────

    /// Find a bank instrument by display name, ignoring underscores, spaces
    /// and case (so "SUITCASE_EP" finds "SUITCASE EP").
    fn find_patch(bank: &[Patch], name: &str) -> Patch {
        let norm = |s: &str| -> String {
            s.chars()
                .filter(|c| *c != '_' && *c != ' ')
                .collect::<String>()
                .to_ascii_uppercase()
        };
        let want = norm(name);
        bank.iter()
            .find(|p| norm(&p.name) == want)
            .cloned()
            .unwrap_or_else(|| panic!("no bank instrument named {name:?}"))
    }

    /// Render one held note at `vel` for `dur_s` seconds and return the
    /// left-channel mono signal.
    fn render_mono_note(patch: &Patch, note: u8, dur_s: f32, vel: u8) -> Vec<f32> {
        let rate = 44100.0f32;
        let frames = (dur_s * rate) as usize;
        let mut eng = Engine::new(patch.clone());
        eng.note_on(note, vel);
        let mut buf = vec![0.0f32; frames * 2];
        eng.render(&mut buf, rate);
        buf.chunks(2).map(|f| f[0]).collect()
    }

    /// RMS of the samples inside the [start_ms, end_ms] window.
    fn window_rms(samples: &[f32], rate: f32, start_ms: f32, end_ms: f32) -> f32 {
        let a = ((start_ms / 1000.0) * rate) as usize;
        let b = (((end_ms / 1000.0) * rate) as usize).min(samples.len());
        if b <= a {
            return 0.0;
        }
        let sum: f32 = samples[a..b].iter().map(|&s| s * s).sum();
        (sum / (b - a) as f32).sqrt()
    }

    /// Zero-crossing rate (crossings per sample) of a mono signal.
    fn mono_zcr(samples: &[f32]) -> f32 {
        if samples.len() < 2 {
            return 0.0;
        }
        let crossings = samples
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        crossings as f32 / samples.len() as f32
    }

    /// Decay-polarity QA: rate2 means "higher = faster decay", so the fast
    /// percussive members must be quiet by the late window, the two-stage
    /// pianos/EP must still ring at their sustain knee, and the sustained
    /// strings/organ must hold their level while the key is down.
    #[test]
    fn decay_polarity_and_two_stage_sustain_qa() {
        let rate = 44100.0f32;
        let bank = factory_bank();

        // Plucks: audible attack, dead by 350..480 ms.
        for name in ["PIZZICATO", "STACCATO STRINGS"] {
            let p = find_patch(&bank, name);
            let s = render_mono_note(&p, 60, 0.5, 100);
            let early = window_rms(&s, rate, 5.0, 60.0);
            let late = window_rms(&s, rate, 350.0, 480.0);
            assert!(
                early > 0.01,
                "{name}: pluck attack too quiet (early {early:.4})"
            );
            assert!(
                late < 0.16 * early,
                "{name}: pluck does not decay (late {late:.4} vs early {early:.4})"
            );
        }

        // Two-stage decay: the level2 sustain knee is still ringing at
        // 350..450 ms for the sustaining grands and EPs.
        for name in ["GRAND 1", "CINEMATIC PIANO", "HALL PIANO", "SUITCASE EP"] {
            let p = find_patch(&bank, name);
            let s = render_mono_note(&p, 60, 0.5, 100);
            let early = window_rms(&s, rate, 5.0, 70.0);
            let sustain = window_rms(&s, rate, 350.0, 450.0);
            assert!(
                early > 0.01,
                "{name}: attack too quiet (early {early:.4})"
            );
            assert!(
                sustain >= 0.10 * early,
                "{name}: sustain knee collapsed (sustain {sustain:.4} vs early {early:.4})"
            );
        }

        // Sustained voices: hold 0.6 s; the late window must stay audible
        // and within half of the mid window.
        for name in ["WARM STRINGS", "CHURCH ORGAN"] {
            let p = find_patch(&bank, name);
            let s = render_mono_note(&p, 60, 0.6, 100);
            let mid = window_rms(&s, rate, 150.0, 250.0);
            let late = window_rms(&s, rate, 450.0, 580.0);
            assert!(
                late > 0.01,
                "{name}: sustains into silence (late {late:.4})"
            );
            assert!(
                late >= 0.5 * mid,
                "{name}: sustains away (late {late:.4} vs mid {mid:.4})"
            );
        }
    }

    /// KLS QA: the top register must stay audible — carriers keep full
    /// volume while only the modulators roll off — and no carrier may carry
    /// a deep downward right-side roll-off.
    #[test]
    fn high_register_carriers_stay_audible_under_kls() {
        let bank = factory_bank();

        // Static guard: a carrier with a downward right curve (< 2) must not
        // have a deep roll-off; deep roll-offs belong to modulators only.
        for p in &bank {
            let alg = crate::dx7::algorithm::ALGORITHMS[p.algorithm as usize];
            for (i, op) in p.operators.iter().enumerate() {
                if alg.carriers[i] && op.kls_right_curve < 2 {
                    assert!(
                        op.kls_right_depth <= 12,
                        "{}: carrier OP{} has right KLS depth {} with curve {} (max 12)",
                        p.name,
                        i + 1,
                        op.kls_right_depth,
                        op.kls_right_curve
                    );
                }
            }
        }

        // Acoustic guard: on the bright KLS members, C6 must stay at least
        // 45% as loud as C4 — tamed brightness, never silenced volume.
        for name in ["BRIGHT GRAND", "GLOCKENSPIEL", "GLASS EP", "CHIME BELLS"] {
            let p = find_patch(&bank, name);
            let c4 = render_mono_note(&p, 60, 0.3, 100);
            let c6 = render_mono_note(&p, 84, 0.3, 100);
            let pk4 = c4.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
            let pk6 = c6.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
            assert!(
                pk6 >= 0.45 * pk4,
                "{name}: C6 too quiet under KLS ({pk6:.4} vs C4 {pk4:.4})"
            );
        }
    }

    /// Feedback QA: every patch with feedback > 0 must keep its feedback
    /// operator alive — a silent fb operator makes the feedback path dead.
    #[test]
    fn feedback_operator_is_active_and_wired() {
        for p in factory_bank() {
            if p.feedback > 0 {
                let alg = crate::dx7::algorithm::ALGORITHMS[p.algorithm as usize];
                let fb = &p.operators[alg.fb_src as usize];
                assert!(
                    fb.level1 > 0,
                    "{}: feedback {} but fb operator OP{} is silent",
                    p.name,
                    p.feedback,
                    alg.fb_src + 1
                );
            }
        }
    }

    /// Envelope-direction QA: on the decaying piano and E.Piano voices no
    /// operator may carry an inverted decay — a level2 above level1 makes
    /// the "decay" segment climb instead of fall (the old FELT GRAND OP2 ran
    /// 46 -> 52, turning the tine modulator into a rise-then-hold). Carriers
    /// and modulators alike.
    #[test]
    fn piano_and_ep_decays_never_invert() {
        for p in factory_bank()
            .iter()
            .filter(|p| p.group == "piano" || p.group == "e.piano")
        {
            for (i, op) in p.operators.iter().enumerate() {
                assert!(
                    op.level2 <= op.level1,
                    "{}: OP{} decay inverts (level1 {} -> level2 {})",
                    p.name,
                    i + 1,
                    op.level1,
                    op.level2
                );
            }
        }
    }

    /// PEG QA: the concert-grand family (UI 5) carries the subtle strike
    /// stretch (L1 = 51 at fast R1, settling through R2), the brass voices
    /// carry the attack scoop (L1 = 48), and every other voice stays
    /// neutral — plus the fixed-frequency hammer thumps exist on exactly
    /// the voices that were asked for them (FELT GRAND + the uprights) at
    /// 110 Hz, and nowhere else in the bank.
    #[test]
    fn peg_and_fixed_freq_land_on_the_right_voices() {
        const GRANDS: [&str; 9] = [
            "GRAND 1",
            "GRAND 2",
            "GRAND 3",
            "BRIGHT GRAND",
            "SHIMMER PIANO",
            "SALOON PIANO",
            "HALL PIANO",
            "LOW GRAND",
            "DREAM PIANO",
        ];
        const BRASS: [&str; 4] = ["BRASS 1", "BREAK FREE BRASS", "SAW BRASS", "BRASS STAB"];
        const THUMP: [&str; 5] = [
            "FELT GRAND",
            "UPRIGHT 1",
            "UPRIGHT 2",
            "STUDIO UPRIGHT",
            "MUTED UPRIGHT",
        ];
        for p in factory_bank() {
            if GRANDS.contains(&p.name.as_str()) {
                assert_eq!(
                    p.peg_levels,
                    [51, 50, 50, 50],
                    "{}: concert grand lost its strike stretch",
                    p.name
                );
                assert_eq!(p.peg_rates, [96, 78, 99, 99], "{}: strike stretch rates", p.name);
            } else if BRASS.contains(&p.name.as_str()) {
                assert_eq!(
                    p.peg_levels,
                    [48, 50, 50, 50],
                    "{}: brass lost its attack scoop",
                    p.name
                );
            } else {
                assert_eq!(
                    p.peg_levels,
                    [50, 50, 50, 50],
                    "{}: unexpected PEG levels",
                    p.name
                );
            }
            let fixed: Vec<&str> = p
                .operators
                .iter()
                .enumerate()
                .filter(|(_, op)| op.fixed_freq_hz > 0.0)
                .map(|(i, op)| {
                    assert!(
                        (op.fixed_freq_hz - 110.0).abs() < 1e-6,
                        "{}: OP{} fixed freq {} is not the 110 Hz hammer",
                        p.name,
                        i + 1,
                        op.fixed_freq_hz
                    );
                    "thump"
                })
                .collect();
            if THUMP.contains(&p.name.as_str()) {
                assert_eq!(fixed.len(), 1, "{}: missing the hammer thump", p.name);
            } else {
                assert!(fixed.is_empty(), "{}: unexpected fixed-freq operator", p.name);
            }
        }
    }

    /// Tonal-ratio QA: the piano, organ and strings groups — except the
    /// bell/prepared/toy/glitter/sparkle voices, which are deliberately
    /// inharmonic — must keep every active carrier on an integer ratio
    /// (`freq_fine == 0`). Unison width comes from `detune`, never from a
    /// fractional fine offset (fine 40 = 1.40x, a tritone, not 40 cents).
    #[test]
    fn tonal_carriers_use_harmonic_ratios() {
        const INHARMONIC: &[&str] = &["BELL", "PREPARED", "TOY", "GLITTER", "SPARKLE"];
        for p in factory_bank() {
            if p.group != "piano" && p.group != "organ" && p.group != "strings" {
                continue;
            }
            if INHARMONIC.iter().any(|x| p.name.contains(x)) {
                continue;
            }
            let alg = crate::dx7::algorithm::ALGORITHMS[p.algorithm as usize];
            for (i, op) in p.operators.iter().enumerate() {
                if alg.carriers[i] && op.level1 > 0 {
                    assert_eq!(
                        op.freq_fine,
                        0,
                        "{}: carrier OP{} sits on the inharmonic ratio {}.{}x — use an integer ratio plus detune",
                        p.name,
                        i + 1,
                        op.freq_coarse,
                        op.freq_fine
                    );
                }
            }
        }
    }

    /// Dynamics QA: every piano voice must scale with the key — render C4 at
    /// velocity 35 and 115 and require at least 2x the RMS at the harder hit.
    /// Catches a velocity-0 carrier or primary modulator pinning the voice at
    /// one level instead of tracking the player.
    #[test]
    fn piano_dynamics_scale_with_velocity() {
        let rate = 44100.0f32;
        for p in factory_bank().iter().filter(|p| p.group == "piano") {
            let lo = window_rms(&render_mono_note(&p, 60, 0.3, 35), rate, 0.0, 300.0);
            let hi = window_rms(&render_mono_note(&p, 60, 0.3, 115), rate, 0.0, 300.0);
            assert!(
                hi >= 2.0 * lo,
                "{}: velocity scaling too weak (rms {lo:.5} at vel 35 vs {hi:.5} at vel 115)",
                p.name
            );
        }
    }

    /// Harmonic-decay QA: higher partials must never ring longer than the
    /// fundamental — in the UI 5 and UI 22 pianos every carrier above 1x
    /// decays at least as fast (rate2 >= fundamental rate2) and carries
    /// keyboard rate scaling — and the dark voices must measure darker than
    /// the warm/room grands.
    #[test]
    fn piano_harmonics_decay_faster_than_fundamental() {
        let bank = factory_bank();
        for p in bank.iter().filter(|p| p.group == "piano") {
            if p.algorithm != 4 && p.algorithm != 21 {
                continue; // UI 5 and UI 22 only
            }
            let alg = crate::dx7::algorithm::ALGORITHMS[p.algorithm as usize];
            let fund = p
                .operators
                .iter()
                .enumerate()
                .find(|(i, op)| alg.carriers[*i] && op.level1 > 0 && op.freq_coarse == 1)
                .unwrap_or_else(|| panic!("{}: no active 1x carrier", p.name));
            for (i, op) in p.operators.iter().enumerate() {
                if !alg.carriers[i] || op.level1 == 0 || op.freq_coarse <= 1 {
                    continue;
                }
                assert!(
                    op.rate2 >= fund.1.rate2,
                    "{}: OP{} ({}x) rate2 {} outlives the fundamental's {}",
                    p.name,
                    i + 1,
                    op.freq_coarse,
                    op.rate2,
                    fund.1.rate2
                );
                assert!(
                    op.rate_scaling >= 2,
                    "{}: OP{} ({}x) carries no keyboard rate scaling",
                    p.name,
                    i + 1,
                    op.freq_coarse
                );
            }
        }
        // Darkness ordering: DARK PIANO must measure darker than WARM GRAND
        // and ROOM GRAND. Raw zero-crossing counts cannot see this — every
        // UI 22 voice sits at the fundamental's crossing rate to six decimals
        // (the 2x/3x partials are ~20 dB down and never flip the composite
        // sign) — so the darkness proxy is the RMS of the first difference,
        // which weights each partial by its harmonic number and adds them in
        // energy: voices with stronger upper structure measure brighter.
        let brightness = |name: &str| {
            let p = find_patch(&bank, name);
            let sig = render_mono_note(&p, 60, 0.3, 100);
            let d: Vec<f32> = sig.windows(2).map(|w| w[0] - w[1]).collect();
            let late = ((0.05 * 44100.0) as usize).min(d.len());
            (d[late..].iter().map(|x| x * x).sum::<f32>() / (d.len() - late) as f32).sqrt()
        };
        let dark = brightness("DARK PIANO");
        let warm = brightness("WARM GRAND");
        let room = brightness("ROOM GRAND");
        assert!(dark < warm, "DARK PIANO brightness {dark:.6} not darker than WARM GRAND {warm:.6}");
        assert!(dark < room, "DARK PIANO brightness {dark:.6} not darker than ROOM GRAND {room:.6}");
    }
}