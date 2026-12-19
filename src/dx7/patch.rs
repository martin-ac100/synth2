//! Patch (voice) data model: parameters, mappings and factory presets.
//!
//! Parameter ranges follow the DX7:
//! * per operator: frequency coarse (0..=31), frequency fine (0..=99),
//!   detune (-7..=7), 4 envelope rates, 4 envelope levels, key-velocity
//!   sensitivity (0..=7), LFO amplitude-modulation sensitivity (0..=3).
//! * per voice: algorithm (0..=31), feedback (0..=7), LFO speed/delay/AMD/
//!   PMD/wave, master volume.
//!
//! Frequency model (DX7 manual): coarse 0 maps to ratio 0.5, coarse 1..=31
//! map to integer ratios 1..31; fine multiplies the ratio by 1.00..1.99.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

/// Number of operators per DX7 voice.
pub const NUM_OPS: usize = 6;
/// Number of DX7 algorithms.
pub const NUM_ALGORITHMS: usize = 32;
/// Polyphony.
pub const POLYPHONY: usize = 16;

/// MIDI note number of A4 (tuning reference).
pub const A4_MIDI: u8 = 69;
/// Tuning reference frequency in Hz.
pub const A4_HZ: f32 = 440.0;

/// One operator within a patch.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperatorPatch {
    /// Coarse frequency 0..=31: 0 -> ratio 0.5, else integer ratio.
    pub freq_coarse: u8,
    /// Fine frequency 0..=99: multiplies the ratio by 1.00..1.99.
    pub freq_fine: u8,
    /// Detune -7..=7.
    pub detune: i8,
    /// Envelope segment 1 (attack) rate, 0..=99 (99 = fastest).
    pub rate1: u8,
    /// Envelope segment 2 (decay) rate, 0..=99.
    pub rate2: u8,
    /// Envelope segment 3 (sustain slope) rate, 0..=99.
    pub rate3: u8,
    /// Envelope segment 4 (release) rate, 0..=99.
    pub rate4: u8,
    /// Envelope split level 1 (attack peak), 0..=99 (99 = full amplitude).
    pub level1: u8,
    /// Envelope split level 2 (end of decay / sustain level), 0..=99 (99 = full amplitude).
    pub level2: u8,
    /// Envelope split level 3 (end of sustain slope), 0..=99 (99 = full amplitude).
    pub level3: u8,
    /// Envelope start level (L4): the release end / note-on start point.
    pub level4: u8,
    /// Key velocity sensitivity (KVS) depth 0..=7.
    pub velocity: u8,
    /// LFO amplitude modulation sensitivity 0..=3.
    pub ams: u8,
    /// Operator waveform 0..=35 (1 = sine, matching the DX7; 2..=32 are a
    /// harmonic-series extension; 33 = saw, 34 = square, 35 = pulse 25% —
    /// extensions the hardware DX7 does not have).
    pub waveform: u8,
    /// Keyboard Rate Scaling 0..=7 (0 = off; higher notes get faster
    /// envelope segments — DX7 `rate_scaling`). `#[serde(default)]` so
    /// patches saved before this field existed load with neutral 0.
    #[serde(default)]
    pub rate_scaling: u8,
    /// Keyboard Level Scaling breakpoint 0..=99 (dexed patch byte). The
    /// scaling hinge sits at MIDI note = breakpoint + 17 (byte 43 = C4/
    /// MIDI 60), with a three-semitone dead zone centred on the hinge.
    #[serde(default)]
    pub kls_breakpoint: u8,
    /// KLS depth below the breakpoint 0..=99.
    #[serde(default)]
    pub kls_left_depth: u8,
    /// KLS depth above the breakpoint 0..=99.
    #[serde(default)]
    pub kls_right_depth: u8,
    /// KLS curve below the breakpoint 0..=3 (0 = -LIN, 1 = -EXP,
    /// 2 = +EXP, 3 = +LIN; -curves attenuate away from the hinge,
    /// +curves boost).
    #[serde(default)]
    pub kls_left_curve: u8,
    /// KLS curve above the breakpoint 0..=3 (0 = -LIN, 1 = -EXP,
    /// 2 = +EXP, 3 = +LIN).
    #[serde(default)]
    pub kls_right_curve: u8,
    /// Operator output level 0..=99 (0 = silent, 99 = full) — the DX7's
    /// per-operator output-level parameter. The engine feeds this into
    /// `compute_outlevel` instead of a hardcoded 99, so +KLS curves have
    /// headroom to boost high notes even when the operator sits below full
    /// level. `#[serde(default = "default_99")]` keeps patches saved before
    /// this field existed loading at the legacy hardcoded 99.
    #[serde(default = "default_99")]
    pub output_level: u8,
    /// Fixed frequency in Hz (0.0 = off): when > 0 the operator runs at
    /// this absolute frequency instead of tracking the keyed note — the
    /// classic trick for inharmonic, pitch-independent acoustic artifacts
    /// (a wooden hammer thump, a body drum). The engine bypasses both the
    /// note ratio and the per-block pitch factor (bend/LFO/PEG) for such
    /// operators, so they stay locked to `fixed_freq_hz` for the life of
    /// the voice. `#[serde(default)]` keeps patches saved before this
    /// field existed loading in ratio mode.
    #[serde(default)]
    pub fixed_freq_hz: f32,
}

/// serde default for `OperatorPatch::output_level`: the legacy hardcoded 99.
fn default_99() -> u8 {
    99
}

/// serde default for `Patch::osc_key_sync`: oscillator key sync on.
fn default_true() -> bool {
    true
}

/// serde default for `Patch::reverb_decay`: a medium room.
fn default_reverb_decay() -> u8 {
    55
}

/// serde default for `Patch::reverb_damp`: moderate HF absorption.
fn default_reverb_damp() -> u8 {
    45
}

/// serde default for `Patch::peg_rates`: the fastest PEG rates (the bank's
/// strike stretch uses 96/78/99/99; neutral patches never get here because
/// their levels are all 50 = 0 cents).
fn default_peg_rates() -> [u8; 4] {
    [99, 99, 99, 99]
}

/// serde default for `Patch::peg_levels`: all-neutral (50 = 0 cents), so
/// patches saved before the pitch envelope existed render bit-identically.
fn default_peg_levels() -> [u8; 4] {
    [50, 50, 50, 50]
}

impl Default for OperatorPatch {
    fn default() -> Self {
        Self {
            freq_coarse: 1,
            freq_fine: 0,
            detune: 0,
            waveform: 1,
            rate1: 50,
            rate2: 40,
            rate3: 30,
            rate4: 40,
            level1: 69, level2: 54, level3: 39, level4: 29,
            velocity: 0,
            ams: 0,
            rate_scaling: 0,
            kls_breakpoint: 0,
            kls_left_depth: 0,
            kls_right_depth: 0,
            kls_left_curve: 0,
            kls_right_curve: 0,
            output_level: 99,
            fixed_freq_hz: 0.0,
        }
    }
}

/// A complete DX7-style patch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    pub name: String,
    /// Instrument group for bank browsing (e.g. "piano", "e.piano",
    /// "organ", "strings", "synth"). Empty for user patches.
    #[serde(default)]
    pub group: String,
    /// Algorithm index 0..=31 (displayed as 1..=32).
    pub algorithm: u8,
    /// Feedback amount 0..=7, applied to the algorithm's feedback edge.
    pub feedback: u8,
    /// LFO speed 0..=99.
    pub lfo_speed: u8,
    /// LFO delay 0..=99.
    pub lfo_delay: u8,
    /// LFO amplitude modulation depth 0..=99.
    pub lfo_amd: u8,
    /// LFO pitch modulation depth 0..=99.
    pub lfo_pmd: u8,
    /// LFO wave 0..=5 (0 triangle, 1 saw down, 2 saw up, 3 square, 4 sine,
    /// 5 sample & hold).
    pub lfo_wave: u8,
    /// Master volume 0..=99.
    pub volume: u8,
    /// The six operators, OP1..OP6.
    pub operators: [OperatorPatch; NUM_OPS],
    /// Oscillator key sync: when true (the default), every note-on resets
    /// each operator's phase and output to zero, so consecutive attacks
    /// start from the same waveform position and the attack transient is
    /// consistent. When false the oscillators free-run across notes.
    /// `#[serde(default = "default_true")]` keeps patches saved before this
    /// field existed loading with sync on.
    #[serde(default = "default_true")]
    pub osc_key_sync: bool,
    /// Room reverb wet mix 0..=99 (0 = bypassed): the engine runs the dry
    /// pair through the 4-channel Hadamard FDN in [`crate::dx7::fx`] and
    /// blends wet in by this amount. `#[serde(default)]` keeps patches
    /// saved before the reverb landed loading dry.
    #[serde(default)]
    pub reverb_mix: u8,
    /// Reverb decay 0..=99 (tail length): 0 is a short room, 99 a long
    /// hall. `#[serde(default = "default_reverb_decay")]` keeps legacy
    /// patches at a medium room.
    #[serde(default = "default_reverb_decay")]
    pub reverb_decay: u8,
    /// Reverb HF damping 0..=99: more damping absorbs highs on every loop
    /// pass, darkening the tail. `#[serde(default = "default_reverb_damp")]`.
    #[serde(default = "default_reverb_damp")]
    pub reverb_damp: u8,
    /// Stereo chorus wet mix 0..=99 (0 = bypassed): the engine runs the dry
    /// pair through the 2-voice quadrature-LFO BBD chorus in
    /// [`crate::dx7::fx`] BEFORE the reverb and blends wet in by this
    /// amount. `#[serde(default)]` keeps patches saved before the chorus
    /// landed loading dry.
    #[serde(default)]
    pub chorus_mix: u8,
    /// Pitch envelope rates, one per stage (0..=99, 99 = fastest), DX7 PEG
    /// R1..R4. The chain runs L4 ->(R1) L1 ->(R2) L2 ->(R3) L3 on key-on
    /// and L3 ->(R4) L4 on release. `#[serde(default = "default_peg_rates")]`
    /// keeps patches saved before the PEG existed at the fastest rates —
    /// harmless, because their neutral levels never move the pitch.
    #[serde(default = "default_peg_rates")]
    pub peg_rates: [u8; 4],
    /// Pitch envelope levels, one per stage (0..=99), DX7 PEG L1..L4 with
    /// the envelope starting at L4. 50 = 0 cents (neutral); the engine maps
    /// the levels around the center onto a +/-2400 cent (+/-24 semitone)
    /// curve — fine around 50, extreme at the ends. `#[serde(default =
    /// "default_peg_levels")]` keeps legacy patches neutral.
    #[serde(default = "default_peg_levels")]
    pub peg_levels: [u8; 4],
}

impl Default for Patch {
    fn default() -> Self {
        Self {
            name: "INIT PATCH".into(),
            group: String::new(),
            algorithm: 0,
            feedback: 3,
            lfo_speed: 30,
            lfo_delay: 0,
            lfo_amd: 0,
            lfo_pmd: 0,
            lfo_wave: 4,
            volume: 75,
            operators: std::array::from_fn(|_| OperatorPatch::default()),
            osc_key_sync: true,
            reverb_mix: 0,
            reverb_decay: 55,
            reverb_damp: 45,
            chorus_mix: 0,
            peg_rates: default_peg_rates(),
            peg_levels: default_peg_levels(),
        }
    }
}

impl Patch {
    /// Frequency ratio for a coarse frequency parameter (0..=31).
    ///
    /// DX7 mapping: 0 -> 0.5, 1 -> 1.0, 2 -> 2.0, ... 31 -> 31.0.
    pub fn coarse_ratio(coarse: u8) -> f32 {
        match coarse.min(31) {
            0 => 0.5,
            p => p as f32,
        }
    }

    /// Fine frequency multiplier (0..=99 -> 1.00..1.99).
    pub fn fine_mult(fine: u8) -> f32 {
        1.0 + (fine.min(99) as f32) / 100.0
    }

    /// Combined operator frequency multiplier (coarse ratio x fine).
    ///
    /// Detune is applied separately by the caller (it is pitch-dependent,
    /// see `detune_cents`); on the DX7 it shifts the note's base frequency
    /// before the coarse/fine ratio is applied.
    pub fn op_multiplier(op: &OperatorPatch) -> f32 {
        Self::coarse_ratio(op.freq_coarse) * Self::fine_mult(op.freq_fine)
    }

    /// Frequency in Hz for a MIDI note at ratio 1.0.
    pub fn note_hz(note: u8) -> f32 {
        let semi = note as f32 - A4_MIDI as f32;
        A4_HZ * 2.0f32.powf(semi / 12.0)
    }

    /// Detune shift in cents for a detune parameter (-7..=7) at a base
    /// (note) frequency in Hz.
    ///
    /// The DX7's detune is not a constant cents-per-unit: on a real DX7
    /// Mark I the shift shrinks as pitch rises (measured ~±8.4 cents at
    /// ±7 for C4, ~±4.7 cents for C6). This is the formula dexed fitted
    /// from those measurements (dx7note.cc): per detune unit the log2
    /// frequency shifts by `0.0209 * exp(-0.396 * log2(f)) * log2(f) / 7`.
    pub fn detune_cents(detune: i8, note_hz: f32) -> f32 {
        let l = note_hz.max(1.0).log2();
        let shift_log2 = 0.0209_f32 * (-0.396_f32 * l).exp() * l / 7.0;
        1200.0 * shift_log2 * detune as f32
    }

    /// Clamp every parameter into its legal range (used for files loaded from
    /// disk or MIDI program changes).
    pub fn sanitize(&mut self) {
        self.name.truncate(32);
        self.group.truncate(16);
        self.algorithm = self.algorithm.min(NUM_ALGORITHMS as u8 - 1);
        self.feedback = self.feedback.min(7);
        self.lfo_speed = self.lfo_speed.min(99);
        self.lfo_delay = self.lfo_delay.min(99);
        self.lfo_amd = self.lfo_amd.min(99);
        self.lfo_pmd = self.lfo_pmd.min(99);
        self.lfo_wave = self.lfo_wave.min(5);
        self.volume = self.volume.min(99);
        self.reverb_mix = self.reverb_mix.min(99);
        self.reverb_decay = self.reverb_decay.min(99);
        self.reverb_damp = self.reverb_damp.min(99);
        self.chorus_mix = self.chorus_mix.min(99);
        for r in self.peg_rates.iter_mut() {
            *r = (*r).min(99);
        }
        for l in self.peg_levels.iter_mut() {
            *l = (*l).min(99);
        }
        for op in &mut self.operators {
            op.freq_coarse = op.freq_coarse.min(31);
            op.freq_fine = op.freq_fine.min(99);
            op.detune = op.detune.clamp(-7, 7);
            op.rate1 = op.rate1.min(99);
            op.rate2 = op.rate2.min(99);
            op.rate3 = op.rate3.min(99);
            op.rate4 = op.rate4.min(99);
            op.level1 = op.level1.min(99);
            op.level2 = op.level2.min(99);
            op.level3 = op.level3.min(99);
            op.level4 = op.level4.min(99);
            op.velocity = op.velocity.min(7);
            op.ams = op.ams.min(3);
            op.waveform = op.waveform.min(35);
            op.rate_scaling = op.rate_scaling.min(7);
            op.kls_breakpoint = op.kls_breakpoint.min(99);
            op.kls_left_depth = op.kls_left_depth.min(99);
            op.kls_right_depth = op.kls_right_depth.min(99);
            op.kls_left_curve = op.kls_left_curve.min(3);
            op.kls_right_curve = op.kls_right_curve.min(3);
            op.output_level = op.output_level.min(99);
            // Fixed frequency: anything below 1 Hz (or non-finite) is ratio
            // mode (0.0); the legal band is 1.0..=10000.0 Hz.
            op.fixed_freq_hz = if op.fixed_freq_hz >= 1.0 && op.fixed_freq_hz.is_finite() {
                op.fixed_freq_hz.min(10000.0)
            } else {
                0.0
            };
        }
    }
}

/// Names of the built-in presets.
pub fn preset_names() -> Vec<String> {
    PRESETS.iter().map(|p| p.name.clone()).collect()
}

/// Factory presets.
pub static PRESETS: LazyLock<Vec<Patch>> = LazyLock::new(|| vec![
    Patch {
        name: "E.PIANO 1".into(),
        group: "e.piano".into(),
        algorithm: 1, // UI 2: OP2->OP1 with OP2 feedback
        feedback: 5,
        lfo_speed: 30,
        lfo_delay: 0,
        lfo_amd: 0,
        lfo_pmd: 4,
        lfo_wave: 4,
        volume: 80,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: default_peg_levels(),
        operators: [
            // OP1 carrier (ratio 1.0)
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 72, rate2: 48, rate3: 32, rate4: 52, level1: 71, level2: 54, level3: 37, level4: 14, velocity: 5, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP2 modulator (ratio 3.5), feedback operator
            OperatorPatch { freq_coarse: 3, freq_fine: 50, detune: 0, waveform: 1, output_level: 99, rate1: 76, rate2: 62, rate3: 48, rate4: 56, level1: 57, level2: 37, level3: 23, level4: 9, velocity: 4, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP3 carrier: quiet high sparkle
            OperatorPatch { freq_coarse: 7, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 80, rate2: 70, rate3: 50, rate4: 60, level1: 39, level2: 19, level3: 9, level4: 4, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP4..OP6 silent
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
    Patch {
        name: "BASS 1".into(),
        group: "synth".into(),
        algorithm: 1, // UI 2
        feedback: 6,
        lfo_speed: 20,
        lfo_delay: 0,
        lfo_amd: 0,
        lfo_pmd: 0,
        lfo_wave: 4,
        volume: 84,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: default_peg_levels(),
        operators: [
            // OP1 carrier (ratio 1.0)
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 85, rate2: 60, rate3: 40, rate4: 65, level1: 77, level2: 59, level3: 41, level4: 21, velocity: 6, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP2 modulator (ratio 1.0) with feedback: square-ish bass
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 85, rate2: 65, rate3: 45, rate4: 62, level1: 59, level2: 39, level3: 24, level4: 11, velocity: 5, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
    Patch {
        name: "POLY PAD".into(),
        group: "synth".into(),
        algorithm: 18, // UI 19: OP2->OP1, OP3->OP2, OP6->OP4+OP5
        feedback: 2,
        lfo_speed: 28,
        lfo_delay: 15,
        lfo_amd: 10,
        lfo_pmd: 8,
        lfo_wave: 4,
        volume: 72,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: default_peg_levels(),
        operators: [
            // OP1 carrier, slow attack
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 35, rate2: 30, rate3: 25, rate4: 30, level1: 74, level2: 59, level3: 44, level4: 27, velocity: 2, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP2 modulator (ratio 1.0)
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 3, waveform: 1, output_level: 99, rate1: 35, rate2: 30, rate3: 25, rate4: 30, level1: 51, level2: 37, level3: 25, level4: 13, velocity: 0, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP3 sub-oscillator (ratio 0.5)
            OperatorPatch { freq_coarse: 0, freq_fine: 50, detune: -3, waveform: 1, output_level: 99, rate1: 35, rate2: 32, rate3: 26, rate4: 32, level1: 44, level2: 29, level3: 19, level4: 9, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP4 carrier (ratio 2.0), quiet
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 38, rate2: 32, rate3: 26, rate4: 32, level1: 54, level2: 39, level3: 27, level4: 14, velocity: 0, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP5 carrier (ratio 2.0), quiet
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 4, waveform: 1, output_level: 99, rate1: 38, rate2: 32, rate3: 26, rate4: 32, level1: 51, level2: 37, level3: 25, level4: 13, velocity: 0, ams: 1, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP6 modulator (ratio 4.0), feedback operator
            OperatorPatch { freq_coarse: 4, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 36, rate2: 32, rate3: 26, rate4: 32, level1: 49, level2: 34, level3: 23, level4: 11, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
    Patch {
        name: "BRASS 1".into(),
        group: "synth".into(),
        algorithm: 15, // UI 16: pure FM tower into OP1
        feedback: 5,
        lfo_speed: 26,
        lfo_delay: 8,
        lfo_amd: 0,
        lfo_pmd: 6,
        lfo_wave: 4,
        volume: 82,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: [48, 50, 50, 50],
        operators: [
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 45, rate3: 35, rate4: 45, level1: 77, level2: 61, level3: 47, level4: 29, velocity: 7, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 62, rate2: 50, rate3: 38, rate4: 48, level1: 61, level2: 44, level3: 31, level4: 17, velocity: 5, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 60, rate2: 48, rate3: 36, rate4: 46, level1: 49, level2: 35, level3: 24, level4: 13, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 4, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 58, rate2: 46, rate3: 34, rate4: 44, level1: 44, level2: 31, level3: 21, level4: 11, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 2, freq_fine: 50, detune: 0, waveform: 1, output_level: 99, rate1: 56, rate2: 44, rate3: 32, rate4: 42, level1: 41, level2: 29, level3: 19, level4: 9, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 3, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 54, rate2: 42, rate3: 30, rate4: 40, level1: 39, level2: 27, level3: 17, level4: 7, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
    Patch {
        name: "GLASS KEY".into(),
        group: "synth".into(),
        algorithm: 21, // UI 22: OP2->OP1, OP6->OP3+OP4+OP5
        feedback: 4,
        lfo_speed: 24,
        lfo_delay: 0,
        lfo_amd: 0,
        lfo_pmd: 3,
        lfo_wave: 4,
        volume: 78,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: default_peg_levels(),
        operators: [
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 90, rate2: 50, rate3: 30, rate4: 45, level1: 74, level2: 54, level3: 34, level4: 14, velocity: 6, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 5, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 92, rate2: 65, rate3: 45, rate4: 55, level1: 59, level2: 39, level3: 24, level4: 11, velocity: 4, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 7, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 88, rate2: 60, rate3: 40, rate4: 50, level1: 44, level2: 24, level3: 13, level4: 5, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 9, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 86, rate2: 58, rate3: 38, rate4: 48, level1: 41, level2: 21, level3: 11, level4: 4, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 11, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 84, rate2: 56, rate3: 36, rate4: 46, level1: 39, level2: 19, level3: 9, level4: 3, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            OperatorPatch { freq_coarse: 8, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 90, rate2: 62, rate3: 42, rate4: 52, level1: 47, level2: 29, level3: 17, level4: 7, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
    Patch {
        // Cathedral drawbar organ in the spirit of the "Who Wants to Live
        // Forever" stacks: five additive sine layers pulled from UI 24's
        // five carriers (OP6 silenced), drawn 16', 8', 4', 2 2/3', 2' with
        // flat sustained envelopes, quick keys and a touch of detune
        // between layers for ensemble shimmer.
        name: "LIVE FOREVER ORGAN".into(),
        group: "organ".into(),
        algorithm: 23, // UI 24: carriers OP1..OP5; OP6 -> OP3/4/5 (silenced)
        feedback: 0,
        lfo_speed: 22,
        lfo_delay: 30,
        lfo_amd: 0,
        lfo_pmd: 3,
        lfo_wave: 4,
        volume: 70,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: default_peg_levels(),
        operators: [
            // OP1: 16' sub-octave (ratio 0.5) — cathedral weight
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 82, rate2: 30, rate3: 30, rate4: 58, level1: 71, level2: 71, level3: 71, level4: 0, velocity: 3, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP2: 8' fundamental (ratio 1.0) — the loudest drawbar
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 84, rate2: 30, rate3: 30, rate4: 60, level1: 77, level2: 77, level3: 77, level4: 0, velocity: 4, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP3: 4' (ratio 2.0), slightly detuned for chorus
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 1, waveform: 1, output_level: 99, rate1: 80, rate2: 30, rate3: 30, rate4: 58, level1: 63, level2: 63, level3: 63, level4: 0, velocity: 2, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP4: 2 2/3' (ratio 3.0)
            OperatorPatch { freq_coarse: 3, freq_fine: 0, detune: -1, waveform: 1, output_level: 99, rate1: 78, rate2: 30, rate3: 30, rate4: 56, level1: 53, level2: 53, level3: 53, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP5: 2' (ratio 4.0)
            OperatorPatch { freq_coarse: 4, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 76, rate2: 30, rate3: 30, rate4: 56, level1: 43, level2: 43, level3: 43, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP6: silent (the routing's modulator/feedback operator)
            OperatorPatch { freq_coarse: 0, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 30, rate2: 30, rate3: 30, rate4: 30, level1: 0, level2: 0, level3: 0, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
    Patch {
        // Big 80s brass synth in the spirit of the "I Want to Break Free"
        // section stabs: UI 22 puts a body carrier (OP1) driven by a 2x
        // brightness modulator (OP2), while a feedback-rich reed (OP6,
        // feedback 5) feeds three upper carriers (OP3/4/5) for the nasal
        // section sheen. Punchy attack with a small scoop, velocity-driven
        // brightness and a hint of delayed vibrato.
        name: "BREAK FREE BRASS".into(),
        group: "synth".into(),
        algorithm: 21, // UI 22: OP2->OP1; OP6->OP3+OP4+OP5; fb OP6
        feedback: 5,
        lfo_speed: 24,
        lfo_delay: 25,
        lfo_amd: 0,
        lfo_pmd: 4,
        lfo_wave: 4,
        volume: 71,
        osc_key_sync: true,
        reverb_mix: 0,
        reverb_decay: 55,
        reverb_damp: 45,
        chorus_mix: 0,
        peg_rates: default_peg_rates(),
        peg_levels: [48, 50, 50, 50],
        operators: [
            // OP1 carrier 1x: the body
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 78, rate2: 52, rate3: 40, rate4: 46, level1: 79, level2: 61, level3: 55, level4: 0, velocity: 6, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP2 modulator 2x: brightness — harder hits get brighter
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 80, rate2: 54, rate3: 42, rate4: 48, level1: 65, level2: 51, level3: 45, level4: 0, velocity: 7, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP3 carrier 2x: sparkle
            OperatorPatch { freq_coarse: 2, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 76, rate2: 50, rate3: 40, rate4: 45, level1: 57, level2: 45, level3: 39, level4: 0, velocity: 3, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP4 carrier 3x: section sheen
            OperatorPatch { freq_coarse: 3, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 74, rate2: 48, rate3: 38, rate4: 44, level1: 47, level2: 41, level3: 35, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP5 carrier 1x, slightly flat: unison thickener
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: -3, waveform: 1, output_level: 99, rate1: 78, rate2: 52, rate3: 40, rate4: 46, level1: 51, level2: 43, level3: 37, level4: 0, velocity: 4, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
            // OP6 feedback modulator 1x: reed harmonics into OP3/OP4/OP5
            OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, waveform: 1, output_level: 99, rate1: 78, rate2: 52, rate3: 40, rate4: 46, level1: 61, level2: 49, level3: 43, level4: 0, velocity: 0, ams: 0, rate_scaling: 0, kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0, kls_left_curve: 0, kls_right_curve: 0, fixed_freq_hz: 0.0 },
        ],
    },
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coarse_ratio_mapping() {
        assert!((Patch::coarse_ratio(0) - 0.5).abs() < 1e-6);
        assert!((Patch::coarse_ratio(1) - 1.0).abs() < 1e-6);
        assert!((Patch::coarse_ratio(2) - 2.0).abs() < 1e-6);
        assert!((Patch::coarse_ratio(31) - 31.0).abs() < 1e-6);
        // out-of-range clamps
        assert!((Patch::coarse_ratio(200) - 31.0).abs() < 1e-6);
    }

    #[test]
    fn fine_multiplier() {
        assert!((Patch::fine_mult(0) - 1.0).abs() < 1e-6);
        assert!((Patch::fine_mult(50) - 1.5).abs() < 1e-6);
        assert!((Patch::fine_mult(99) - 1.99).abs() < 1e-6);
    }

    #[test]
    fn note_frequency() {
        assert!((Patch::note_hz(69) - 440.0).abs() < 1e-3);
        assert!((Patch::note_hz(81) - 880.0).abs() < 1e-3);
        assert!((Patch::note_hz(60) - 261.63).abs() < 0.01);
    }

    #[test]
    fn op_multiplier_composition() {
        let op = OperatorPatch { freq_coarse: 3, freq_fine: 50, detune: 0, ..OperatorPatch::default() };
        // coarse 3 -> ratio 3.0; fine 50 -> x1.5. Detune is pitch-dependent
        // and applied separately (see detune_mapping).
        assert!((Patch::op_multiplier(&op) - 4.5).abs() < 1e-4);
    }

    #[test]
    fn detune_mapping() {
        assert_eq!(Patch::detune_cents(0, 261.63), 0.0);
        // Real DX7 Mark I measurements (dexed dx7note.cc formula):
        // ±7 spans ~±8.4 cents at C4 and ~±4.7 cents at C6.
        let c4 = Patch::detune_cents(7, 261.63);
        assert!((c4 - 8.4).abs() < 0.3, "C4 +7 -> {c4} cents");
        assert!((Patch::detune_cents(-7, 261.63) + c4).abs() < 1e-3);
        let c6 = Patch::detune_cents(7, 1046.5);
        assert!((c6 - 4.7).abs() < 0.3, "C6 +7 -> {c6} cents");
        // The cent shift shrinks with pitch: low notes detune wider.
        assert!(Patch::detune_cents(7, 65.41) > c6);
    }

    #[test]
    fn presets_are_valid() {
        for p in PRESETS.iter() {
            assert!(p.algorithm < NUM_ALGORITHMS as u8, "{}: algorithm", p.name);
            assert!(p.feedback <= 7, "{}: feedback", p.name);
            assert!(p.volume <= 99);
            assert!(p.lfo_wave <= 5);
            for op in &p.operators {
                assert!(op.freq_coarse <= 31);
                assert!(op.freq_fine <= 99);
                assert!(op.waveform <= 35);
                for r in [op.rate1, op.rate2, op.rate3, op.rate4] {
                    assert!(r <= 99);
                }
                for l in [op.level1, op.level2, op.level3, op.level4] {
                    assert!(l <= 99);
                }
                assert!(op.velocity <= 7);
                assert!(op.ams <= 3);
            }
        }
    }
}