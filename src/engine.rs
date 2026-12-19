//! The audio engine: a pool of DX7 voices rendered sample-serial.
//!
//! Each voice holds an `Arc<Patch>` (swapped atomically on patch changes from
//! the TUI thread) plus its envelopes, oscillator states, LFO and pitch
//! envelope. Rendering walks the algorithm in topological order in 64-sample
//! blocks (the DX7's own cadence): once per block the 4-stage envelopes and
//! the PEG advance and per-op gains are computed, then gains are linearly
//! interpolated across the block. Operators with `fixed_freq_hz > 0` run at
//! their absolute frequency, bypassing note ratio, detune and the pitch
//! factor (bend/LFO/PEG) entirely — the home of inharmonic acoustic
//! artifacts like a wooden hammer thump. Carriers are summed and scaled
//! (`0.35 / sqrt(carrier_count)` per-voice normalization for headroom). The
//! raw stereo sum then runs through the stereo chorus (a zero-allocation
//! 2-voice quadrature-LFO BBD, `dx7/fx.rs`), the room reverb (a
//! zero-allocation 4-channel Hadamard FDN, `dx7/fx.rs`), the master volume
//! taper, the soft saturator and the per-channel DC blocker, so effect
//! tails stay soft-limited and DC-free.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use crate::dx7::algorithm::{Algorithm, ALGORITHMS};
use crate::dx7::operator::{
    compute_outlevel, level_gain, lfo_pmd_to_cents, rate_to_units_per_sec, scale_level, scale_rate,
    DexedEnvelope, LfoState, OperatorState, WaveTables, BLOCK_SAMPLES,
};
use crate::dx7::fx::{FdnReverb, StereoChorus};
use crate::dx7::patch::{Patch, POLYPHONY};

/// FM modulation depth in cycles of the modulator. The dexed reference adds
/// the modulator's post-gain output to the target's phase input 1:1 (weight
/// 1.0); this constant matches it.
const FM_DEPTH: f32 = 1.0;

/// DX7 pitch-envelope level (0..=99) to pitch offset in cents.
///
/// 50 is the neutral center (exactly 0 cents). The curve is a 1.5-power
/// around the center: fine control near 50 (a 2-level deviation moves
/// ~20 cents — the piano hammer stretch and the brass attack scoop live in
/// this region) and steep at the ends, clamped to ±2400 cents (±24
/// semitones) at levels 0 and 99.
fn peg_cents_at(level: f32) -> f32 {
    let x = level - 50.0;
    let mag = (x.abs() / 49.0).powf(1.5) * 2400.0;
    x.signum() * mag.min(2400.0)
}

/// The 4-stage pitch envelope (DX7 PEG): the same L4 ->(R1) L1 ->(R2) L2
/// ->(R3) L3 chain as the amplitude envelope, but in pitch. State is
/// evaluated once per render block — the per-sample pitch-factor
/// interpolation in `render_block` glides the block's PEG step, so the
/// envelope never steps at the 689 Hz block edges.
#[derive(Clone, Copy, Debug)]
pub struct PitchEnv {
    /// Segment: 0..=2 run the note-on chain toward L1/L2/L3, 3 parks at L3
    /// (sustain hold), 4 runs the release L3 -> L4.
    seg: u8,
    /// Current pitch level in DX7 level units (50 = neutral), continuous so
    /// the block-level steps stay smooth.
    level: f32,
}

impl PitchEnv {
    /// A parked, neutral envelope (never keyed): holds L3 = 50 = 0 cents.
    fn new() -> Self {
        Self { seg: 3, level: 50.0 }
    }

    /// Key-on: restart the chain at L4 (the DX7 PEG always starts from the
    /// last level) and run R1/R2/R3 toward L1/L2/L3.
    fn key_on(&mut self, levels: [u8; 4]) {
        self.seg = 0;
        self.level = levels[3] as f32;
    }

    /// Key-off: run the release segment R4 back toward L4.
    fn key_off(&mut self) {
        self.seg = 4;
    }

    /// Advance `n` samples along the segment chain and return the pitch
    /// offset in cents for this block. A fast segment can complete (and
    /// hand over to the next) inside one block; the leftover time budget
    /// carries into the following segment. Levels all 50 keep the level
    /// pinned at exactly 50.0, so the offset is exactly 0.0 and the render
    /// is bit-identical to a patch without a PEG.
    fn advance(&mut self, n: u32, rates: [u8; 4], levels: [u8; 4], sample_rate: f32) -> f32 {
        let mut budget = n as f32 / sample_rate; // seconds of this block
        loop {
            let (target, rate) = match self.seg {
                0 => (levels[0] as f32, rates[0]),
                1 => (levels[1] as f32, rates[1]),
                2 => (levels[2] as f32, rates[2]),
                // Sustain holds L3; release runs L3 -> L4.
                3 => (levels[2] as f32, rates[2]),
                _ => (levels[3] as f32, rates[3]),
            };
            let speed = rate_to_units_per_sec(rate); // level units / second
            let dist = target - self.level;
            let need = dist.abs() / speed; // seconds to close the segment
            if need <= budget {
                self.level = target;
                budget -= need;
                if self.seg >= 3 {
                    break; // parked (sustain hold or release finished)
                }
                self.seg += 1;
            } else {
                self.level += dist.signum() * budget * speed;
                break;
            }
        }
        peg_cents_at(self.level)
    }
}

/// One voice: patch + envelopes + oscillator states + LFO + the algorithm
/// cache, described in the module docs.
pub struct Voice {
    pub patch: Arc<Patch>,
    /// Per-operator envelopes (dexed-faithful).
    pub envs: [DexedEnvelope; 6],
    /// Per-operator oscillator phase/output state.
    pub ops: [OperatorState; 6],
    /// Previous per-block gain per operator (for within-block interpolation).
    pub prev_gain: [f32; 6],
    /// Per-operator base phase increment per sample (Hz / sample_rate),
    /// excluding bend/LFO pitch (applied per block as a single factor).
    /// Fixed-frequency operators (`fixed_freq_hz > 0`) carry their absolute
    /// Hz / sample_rate here instead.
    pub freq_inc: [f32; 6],
    /// Per-operator fixed-frequency flag: when true the operator's phase
    /// advances by `freq_inc[i]` alone — the per-block pitch factor (bend /
    /// LFO / PEG) is bypassed, so the operator stays locked to its absolute
    /// frequency for the life of the voice.
    pub fixed_freq: [bool; 6],
    /// Modulation routing from the algorithm: for each op, the source ops
    /// that modulate it (flattened from `Algorithm::mod_matrix`).
    pub mod_pairs: [[u8; 6]; 6],
    pub mod_counts: [u8; 6],
    pub lfo: LfoState,
    pub note: u8,
    pub velocity: u8,
    /// Monotonic counter for voice stealing (lower = older).
    pub started_at: u64,
    /// Global pitch bend in semitones (applied at render).
    pub bend: f32,
    /// Cached algorithm for the voice's patch.
    pub algorithm: Algorithm,
    /// Feedback buffer: [source output sample t-2, source output sample t-1].
    pub fb_buf: [f32; 2],
    /// Previous per-block AMD factor (interpolated per sample in the loop).
    pub prev_amp_mod: [f32; 6],
    /// Previous per-block pitch factor (bend + LFO). The factor is
    /// linearly interpolated from this value to the block's target across
    /// the block, so bends and wheel sweeps glide instead of stepping at
    /// the 689 Hz block edges.
    pub prev_pitch_factor: f32,
    /// The 4-stage pitch envelope (DX7 PEG): evaluated once per block, its
    /// cents offset folds into the block's pitch factor alongside bend and
    /// LFO PMD.
    pub peg: PitchEnv,
    /// True while the sustain pedal holds this voice (key released, envelope
    /// parked in the sustain stage until the pedal lifts).
    pub sustained: bool,
    pub carrier_count: usize,
    /// When true the voice is active (may still be in release).
    pub active: bool,
    /// When true the key is still held.
    pub key_held: bool,
    /// Sample rate at which the voice was created (for envelope scaling).
    pub sample_rate: f32,
}

impl Voice {
    fn new() -> Self {
        Self {
            patch: Arc::new(Patch::default()),
            envs: std::array::from_fn(|_| DexedEnvelope::new()),
            ops: std::array::from_fn(|_| OperatorState::new()),
            prev_gain: [0.0; 6],
            freq_inc: [0.0; 6],
            fixed_freq: [false; 6],
            mod_pairs: [[0; 6]; 6],
            mod_counts: [0; 6],
            lfo: LfoState::new(),
            note: 60,
            velocity: 64,
            started_at: 0,
            bend: 0.0,
            algorithm: ALGORITHMS[0],
            fb_buf: [0.0, 0.0],
            prev_amp_mod: [1.0; 6],
            prev_pitch_factor: 1.0,
            peg: PitchEnv::new(),
            sustained: false,
            carrier_count: 2,
            active: false,
            key_held: false,
            sample_rate: 44100.0,
        }
    }

    /// Load a patch with fresh note-on semantics (restart all envelopes).
    pub fn set_patch(&mut self, patch: Arc<Patch>, tick: u64, sample_rate: f32) {
        self.patch = patch.clone();
        self.algorithm = ALGORITHMS[(self.patch.algorithm as usize).min(31)];
        self.carrier_count = self.algorithm.carrier_count();
        self.fb_buf = [0.0, 0.0];
        self.prev_gain = [0.0; 6];
        // AMD factors are per-note state: a recycled voice must not ramp
        // from the previous note's final AMD gain over its first block.
        self.prev_amp_mod = [1.0; 6];
        // Pitch-factor ramp starts neutral: the block interpolates from
        // here to the bend/LFO target, never from a stolen voice's last.
        self.prev_pitch_factor = 1.0;
        // The PEG restarts from L4 on every key-on (DX7 behavior).
        self.peg.key_on(patch.peg_levels);
        // Oscillator key sync: every note-on restarts the operators from
        // phase 0 with a clean output, so consecutive attacks are identical
        // transients (opt out per patch with osc_key_sync = false).
        if patch.osc_key_sync {
            for op in self.ops.iter_mut() {
                op.phase = 0.0;
                op.out = 0.0;
            }
        }
        self.started_at = tick;
        self.active = true;
        self.key_held = true;
        self.sample_rate = sample_rate;
        for (i, op) in self.patch.operators.iter().enumerate() {
            // KLS/KRS are per-note constants (dexed dx7note.cc::init): the
            // level offset folds into the envelope target, the rate offset
            // into every segment's qrate. Computed here at note-on only —
            // never in the render path.
            let kls = scale_level(
                self.note,
                op.kls_breakpoint,
                op.kls_left_depth,
                op.kls_right_depth,
                op.kls_left_curve,
                op.kls_right_curve,
            );
            let outlevel = compute_outlevel(op.output_level, self.velocity, op.velocity, kls);
            let krs = scale_rate(self.note, op.rate_scaling);
            self.envs[i].init(
                [op.rate1, op.rate2, op.rate3, op.rate4],
                [op.level1, op.level2, op.level3, op.level4],
                outlevel,
                krs,
                sample_rate,
            );
        }
        self.refresh_frequency_cache();
    }

    /// Refresh the per-sample frequency cache and modulation routing after
    /// note/patch changes. Every term here is constant within a render
    /// block, so the per-sample loop only adds a precomputed increment
    /// instead of re-evaluating powf/log2/exp chains per sample per op.
    fn refresh_frequency_cache(&mut self) {
        let note_hz = Patch::note_hz(self.note);
        for (i, op) in self.patch.operators.iter().enumerate() {
            if op.fixed_freq_hz > 0.0 {
                // Fixed-frequency operator: absolute Hz, no note ratio and
                // no detune — the render loop also bypasses the pitch
                // factor for it (see `fixed_freq`).
                self.fixed_freq[i] = true;
                self.freq_inc[i] = op.fixed_freq_hz / self.sample_rate;
                continue;
            }
            self.fixed_freq[i] = false;
            let detune = 2.0f32.powf(Patch::detune_cents(op.detune, note_hz) / 1200.0);
            self.freq_inc[i] =
                note_hz * Patch::op_multiplier(op) * detune / self.sample_rate;
        }
        for (i, row) in self.algorithm.mod_matrix.iter().enumerate() {
            let mut c = 0usize;
            for j in 0..6 {
                if row[j] {
                    self.mod_pairs[i][c] = j as u8;
                    c += 1;
                }
            }
            self.mod_counts[i] = c as u8;
        }
    }

    /// Swap the patch live without retriggering (TUI edit): keep envelope
    /// phases and oscillator state, recompute targets and the algorithm.
    pub fn update_patch(&mut self) {
        let patch = self.patch.clone();
        let prev_fb = (self.algorithm.fb_src, self.algorithm.fb_dst);
        self.algorithm = ALGORITHMS[(patch.algorithm as usize).min(31)];
        self.carrier_count = self.algorithm.carrier_count();
        // The feedback edge (and hence the buffer's meaning) only changes
        // with the algorithm: reset it then, so live edits of other
        // parameters do not click ringing notes.
        if prev_fb != (self.algorithm.fb_src, self.algorithm.fb_dst) {
            self.fb_buf = [0.0, 0.0];
        }
        for (i, op) in patch.operators.iter().enumerate() {
            let kls = scale_level(
                self.note,
                op.kls_breakpoint,
                op.kls_left_depth,
                op.kls_right_depth,
                op.kls_left_curve,
                op.kls_right_curve,
            );
            let outlevel = compute_outlevel(op.output_level, self.velocity, op.velocity, kls);
            let krs = scale_rate(self.note, op.rate_scaling);
            self.envs[i].update(
                [op.rate1, op.rate2, op.rate3, op.rate4],
                [op.level1, op.level2, op.level3, op.level4],
                outlevel,
                krs,
                self.sample_rate,
            );
        }
        self.refresh_frequency_cache();
    }

    /// Note-off: start releases (the voice keeps sounding through release).
    pub fn note_off(&mut self) {
        self.key_held = false;
        for env in self.envs.iter_mut() {
            env.keydown(false);
        }
        // The PEG runs its release segment (L3 -> L4) alongside the
        // amplitude envelopes.
        self.peg.key_off();
    }

    /// True while any carrier's envelope is still moving (not parked at
    /// the release target). A parked envelope holds a fixed, inaudible
    /// residual level, so the voice is recycled once all carriers reach ix 4.
    pub fn carrier_active(&self) -> bool {
        for (i, &c) in self.algorithm.carriers.iter().enumerate() {
            if c && self.envs[i].ix < 4 {
                return true;
            }
        }
        false
    }

    /// Render `n` samples into `out` (a block of at most 64 frames).
    /// `mod_wheel` is the engine's current CC 1 position (0.0..=1.0).
    fn render_block(&mut self, out: &mut [f32], wt: &WaveTables, sample_rate: f32, mod_wheel: f32) {
        let n = out.len().min(BLOCK_SAMPLES);
        if n == 0 {
            return;
        }
        // Borrow, never clone: the patch is immutable for the whole block
        // and the audio thread must not touch refcounts it does not own.
        let patch = &self.patch;
        let alg = self.algorithm;
        let mut fb_buf = self.fb_buf;
        let dt = 1.0 / sample_rate;

        // --- envelope advance: once per block ---
        let mut op_gains = [0.0f32; 6];
        let mut dgains = [0.0f32; 6];
        let mut new_prev = [0.0f32; 6];
        for i in 0..6 {
            // Release finished (ix == 4): the envelope parks at the release
            // target, which is NOT zero for presets with level4 > 0 (e.g.
            // POLY PAD leaves ≈ -48 dB). Recycling the voice at that level
            // would step straight to silence (a click), so fade to zero over
            // this block instead; Engine::render recycles once prev_gain
            // has faded out.
            let gain = if self.envs[i].ix >= 4 {
                0.0
            } else {
                level_gain(self.envs[i].getsample())
            };
            dgains[i] = (gain - self.prev_gain[i]) / n as f32;
            op_gains[i] = self.prev_gain[i];
            new_prev[i] = gain;
        }
        self.prev_gain = new_prev;

        // --- LFO: once per block (DX7 cadence) ---
        let lfo_val = self.lfo.process(n as f32 * dt, patch.lfo_speed, patch.lfo_delay, patch.lfo_wave);
        // Mod wheel adds up to +50 cents of LFO pitch depth (vibrato) on top
        // of the patch's own PMD — expressive even when lfo_pmd == 0.
        let pmd_cents = (lfo_pmd_to_cents(patch.lfo_pmd) + mod_wheel * 50.0) * lfo_val;
        // Pitch envelope: one evaluation per block (its step is glided by
        // the pitch-factor interpolation below). Neutral levels (all 50)
        // return exactly 0.0, leaving the render bit-identical.
        let peg_cents = self.peg.advance(n as u32, patch.peg_rates, patch.peg_levels, sample_rate);

        // Per-operator AMD targets (LFO amplitude modulation, documented
        // linearized approximation — see operator.rs). AMD attenuates only:
        // the factor scales the operator's gain DOWN from unity (the DX7's
        // LFO amplitude modulation never boosts above 1.0). LFO trough
        // (lfo_val = -1) gives full depth; the peak gives unity. Stepping
        // the factor once per 64-sample block produces zipper noise at fast
        // LFO speeds, so interpolate it per sample below.
        let mut amp_mod = [0.0f32; 6];
        let mut damp_mod = [0.0f32; 6];
        // Mod wheel boosts AMD depth by up to +0.5 (clamped to 1.0), but
        // only for operators that opted into AMS — the wheel never forces
        // tremolo onto patches without it.
        let amd_base = (patch.lfo_amd.min(99) as f32 / 99.0 + mod_wheel * 0.5).min(1.0);
        for (i, op) in patch.operators.iter().enumerate() {
            let target = if op.ams > 0 {
                let depth = amd_base * (op.ams.min(3) as f32 / 3.0);
                (1.0 - depth * 0.5 * (1.0 - lfo_val)).max(0.0)
            } else {
                1.0
            };
            amp_mod[i] = self.prev_amp_mod[i];
            damp_mod[i] = (target - self.prev_amp_mod[i]) / n as f32;
            self.prev_amp_mod[i] = target;
        }
        // Per-voice normalization: a multi-carrier algorithm sums up to
        // carrier_count unity-magnitude carriers; a flat /2 hard-clipped
        // 6-carrier algorithms, so scale by 1/sqrt(carriers) with headroom.
        let norm = 0.35 / (self.carrier_count.max(1) as f32).sqrt();

        // Bend + LFO pitch modulation + PEG: the block's target factor is
        // computed once, then linearly interpolated from the previous
        // block's factor across the block, so bend, wheel and PEG glides
        // never step at the 689 Hz block edges.
        let bend_cents = self.bend * 100.0;
        let cur_pf = 2.0f32.powf((bend_cents + pmd_cents + peg_cents) / 1200.0);
        let mut pf = self.prev_pitch_factor;
        let pf_delta = (cur_pf - pf) / n as f32;
        self.prev_pitch_factor = cur_pf;

        for s in 0..n {
            // Gain + AMD + pitch-factor interpolation: all advance once per
            // sample.
            for i in 0..6 {
                op_gains[i] += dgains[i];
                amp_mod[i] += damp_mod[i];
            }
            pf += pf_delta;

            let mut carrier_sum = 0.0f32;
            for &op_idx in alg.order.iter() {
                let i = op_idx as usize;
                let op = &patch.operators[i];

                // FM input: post-gain outputs in cycles, weight 1.0, via the
                // precomputed modulation routing (no per-sample bool scan).
                let mut fm = 0.0f32;
                let mp = self.mod_pairs[i];
                let mc = self.mod_counts[i] as usize;
                for k in 0..mc {
                    fm += self.ops[mp[k] as usize].out * FM_DEPTH;
                }
                // Feedback: the algorithm's feedback edge carries the source
                // operator's last two outputs (one-sample delayed, averaged),
                // with a 1:2:4... attenuation per feedback level.
                if alg.fb_dst as usize == i && patch.feedback > 0 {
                    // dexed's attenuation: 9 - feedback (one step deeper
                    // than the old 8 - feedback, which folded chaotically
                    // at fb 6..7 on hot operators).
                    let fb_shift = 9 - patch.feedback.min(7) as u32;
                    let scaled_fb = (fb_buf[0] + fb_buf[1]) / (1u32 << (fb_shift + 1)) as f32;
                    fm += scaled_fb * FM_DEPTH;
                    // One-sample shift: buffer now holds [src[t-1]].
                    fb_buf[0] = fb_buf[1];
                }

                // Advance the oscillator phase with the per-sample
                // increment (freq_inc x interpolated pitch factor; kept in
                // [0, 1) to avoid f32 precision loss over long tails).
                // Fixed-frequency operators bypass the pitch factor: their
                // increment is absolute, so bend/LFO/PEG never move them.
                let inc_s = if self.fixed_freq[i] {
                    self.freq_inc[i]
                } else {
                    self.freq_inc[i] * pf
                };
                let st = &mut self.ops[i];
                st.phase += inc_s;
                if st.phase >= 1.0 {
                    // Truncate instead of `%= 1.0` (fmod is a libm call in
                    // debug builds); inc can exceed 1.0 for high ratios.
                    st.phase -= st.phase as i32 as f32;
                }

                // Waveform: interpolated table lookup. Waveforms 33..=35
                // select a band-limited octave mip so upper octaves never
                // alias past Nyquist; everything else is the classic
                // interpolated table (table 1 is the pure sine; linear
                // interpolation over 1024 entries is transparent,
                // ~-90 dB THD, and far cheaper than a per-sample sin()).
                let mod_phase = st.phase + fm;
                let wave = wt.sample_bandlimited(op.waveform, mod_phase, inc_s);

                let out_v = wave * op_gains[i] * amp_mod[i];
                self.ops[i].out = out_v;

                // Feedback source write: the source's post-gain output feeds
                // the feedback buffer (the target reads it next sample).
                if alg.fb_src as usize == i && patch.feedback > 0 {
                    fb_buf[1] = out_v;
                }

                if alg.carriers[i] {
                    carrier_sum += out_v;
                }
            }

            out[s] = carrier_sum * norm;
        }

        self.fb_buf = fb_buf;
    }
}

/// The polyphonic engine.
pub struct Engine {
    voices: Vec<Voice>,
    wave_tables: WaveTables,
    tick: u64,
    /// Shared patch slot: the TUI thread writes a new Arc; the engine clones
    /// it on note-on and on master-volume reads.
    shared_patch: Arc<Mutex<Arc<Patch>>>,
    /// Master volume mirror for the audio thread: `set_patch` stores the
    /// patch volume here so `Engine::render` never locks `shared_patch`.
    master_volume: AtomicU8,
    /// Previous block's master-volume taper: the volume is linearly
    /// interpolated from this value to the current one across each
    /// 64-sample block, so volume drags glide instead of stepping.
    prev_vol: f32,
    /// Room reverb: zero-allocation 4-channel Hadamard FDN (dx7/fx.rs).
    /// Fed the raw stereo sum before the master volume ramp, the soft
    /// saturator and the DC blocker, so the tail stays soft-limited and
    /// DC-free. `mix == 0` bypasses it bit-exactly.
    reverb: FdnReverb,
    /// Reverb parameter mirrors for the audio thread (same pattern as
    /// `master_volume`: `set_patch` stores them, `render` reads the
    /// atomics and never locks `shared_patch`).
    reverb_mix: AtomicU8,
    reverb_decay: AtomicU8,
    reverb_damp: AtomicU8,
    /// Stereo chorus: zero-allocation 2-voice quadrature-LFO BBD chorus
    /// (dx7/fx.rs). Runs on the raw stereo sum right BEFORE the room
    /// reverb, so the reverb hears the widened image; `mix == 0` bypasses
    /// it bit-exactly.
    chorus: StereoChorus,
    /// Chorus mix mirror for the audio thread (same AtomicU8 pattern).
    chorus_mix: AtomicU8,
    /// Sample rate of the current render (used at note-on for envelope scaling).
    sample_rate: f32,
    /// Per-block scratch owned by the engine (no allocation per callback).
    scratch: Vec<f32>,
    /// DC blocker state per channel: [x_prev, y_prev].
    dc: [[f32; 2]; 2],
    /// Sustain pedal (MIDI CC 64) currently down.
    sustain: bool,
    /// Mod wheel (MIDI CC 1), normalized 0.0..=1.0. Performance modulation
    /// on top of the patch: adds LFO pitch depth (vibrato) and, for
    /// operators that opted into AMS, extra amplitude depth (tremolo).
    /// Not reset by panic/all-notes-off: the wheel is a continuous
    /// controller, and its physical position persists like on hardware.
    mod_wheel: f32,
}

/// Stereo voice-spread depth: notes four octaves below/above C4 sit at
/// ±0.22, everything between glides linearly — a pitch-anchored image
/// instead of the old alternating L/R voice slots.
const PAN_DEPTH: f32 = 0.22;
/// DC blocker pole (~10 Hz corner at 44.1 kHz).
const DC_POLE: f32 = 0.99858;

/// Master-volume taper: 0 = silent, 99 = full; squared for an
/// audio-friendly (perceptual) law.
fn volume_taper(volume: u8) -> f32 {
    let v = volume.min(99) as f32 / 99.0;
    v * v
}

/// 1-pole DC blocker over a `[x_prev, y_prev]` state pair:
/// `y = x - x_prev + DC_POLE * y_prev`.
fn dc_block(state: &mut [f32; 2], x: f32) -> f32 {
    let y = x - state[0] + DC_POLE * state[1];
    state[0] = x;
    state[1] = y;
    y
}

impl Engine {
    /// Create an engine with the given starting patch.
    pub fn new(patch: Patch) -> Self {
        let vol = patch.volume.min(99);
        let (rev_mix, rev_decay, rev_damp) = (
            patch.reverb_mix.min(99),
            patch.reverb_decay.min(99),
            patch.reverb_damp.min(99),
        );
        let cho_mix = patch.chorus_mix.min(99);
        let shared = Arc::new(Mutex::new(Arc::new(patch)));
        Self {
            voices: (0..POLYPHONY).map(|_| Voice::new()).collect(),
            wave_tables: WaveTables::new(),
            tick: 0,
            shared_patch: shared,
            master_volume: AtomicU8::new(vol),
            prev_vol: volume_taper(vol),
            reverb: FdnReverb::new(),
            reverb_mix: AtomicU8::new(rev_mix),
            reverb_decay: AtomicU8::new(rev_decay),
            reverb_damp: AtomicU8::new(rev_damp),
            chorus: StereoChorus::new(),
            chorus_mix: AtomicU8::new(cho_mix),
            sample_rate: 44100.0,
            scratch: Vec::new(),
            dc: [[0.0; 2]; 2],
            sustain: false,
            mod_wheel: 0.0,
        }
    }

    /// Replace the current patch (live). Existing voices keep their Arc until
    /// they finish; new notes and master volume use the new patch.
    pub fn set_patch(&self, patch: Patch) {
        let p = Arc::new(patch);
        // Mirror the master volume for the audio thread: render reads the
        // atomic and never touches the shared-patch mutex.
        self.master_volume.store(p.volume.min(99), Ordering::Relaxed);
        // Same mirror for the reverb parameters (mix/decay/damp).
        self.reverb_mix.store(p.reverb_mix.min(99), Ordering::Relaxed);
        self.reverb_decay.store(p.reverb_decay.min(99), Ordering::Relaxed);
        self.reverb_damp.store(p.reverb_damp.min(99), Ordering::Relaxed);
        // And for the chorus mix.
        self.chorus_mix.store(p.chorus_mix.min(99), Ordering::Relaxed);
        *self.shared_patch.lock().unwrap() = p.clone();
    }

    /// Replace the shared patch AND push it live to all currently active
    /// voices (TUI editing: changes apply to ringing notes immediately).
    pub fn apply_patch(&mut self, patch: Patch) {
        self.set_patch(patch);
        let arc: Arc<Patch> = self.shared_patch.lock().unwrap().clone();
        for v in self.voices.iter_mut() {
            if v.active {
                v.patch = arc.clone();
                v.update_patch();
            }
        }
    }

    /// Current shared patch (for the TUI).
    pub fn current_patch(&self) -> Patch {
        let guard = self.shared_patch.lock().unwrap();
        (**guard).clone()
    }

    /// Note-on: allocate a voice (stealing the oldest if all are busy).
    pub fn note_on(&mut self, note: u8, velocity: u8) {
        let patch = self.shared_patch.lock().unwrap().clone();
        // Allocation order: a free voice; then retrigger the OLDEST voice
        // already released on this note (restrike — includes pedal-sustained
        // voices, since the key is being pressed again); then steal the OLDEST
        // released voice that the sustain pedal is NOT holding (cutting
        // sustained chords short is a last resort); then any released voice;
        // finally the oldest voice overall. Stealing by age (not slot index)
        // keeps long release tails from lingering in high slots while slot 0
        // is recycled over and over.
        let idx = self
            .voices
            .iter()
            .position(|v| !v.active)
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.active && !v.key_held && v.note == note)
                    .min_by_key(|(_, v)| v.started_at)
                    .map(|(i, _)| i)
            })
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.active && !v.key_held && !v.sustained)
                    .min_by_key(|(_, v)| v.started_at)
                    .map(|(i, _)| i)
            })
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.active && !v.key_held)
                    .min_by_key(|(_, v)| v.started_at)
                    .map(|(i, _)| i)
            })
            .unwrap_or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.started_at)
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            });
        self.tick += 1;
        let bend = self.current_bend();
        let v = &mut self.voices[idx];
        v.velocity = velocity;
        v.note = note;
        v.bend = bend;
        v.set_patch(patch, self.tick, self.sample_rate);
        // Reset the LFO for the new note (DX7: LFO phase resets on key-on).
        v.lfo = LfoState::new();
        v.sustained = false;
    }

    /// Current pitch bend (kept on voices; new voices inherit it).
    fn current_bend(&self) -> f32 {
        self.voices.iter().find(|v| v.active).map(|v| v.bend).unwrap_or(0.0)
    }

    /// Note-off for a specific note (any matching held voice).
    pub fn note_off(&mut self, note: u8) {
        for v in self.voices.iter_mut() {
            if v.active && v.note == note && v.key_held {
                if self.sustain {
                    // Sustain pedal down: keep the voice ringing in its
                    // sustain stage until the pedal lifts.
                    v.key_held = false;
                    v.sustained = true;
                } else {
                    v.note_off();
                }
            }
        }
    }

    /// Sustain pedal (MIDI CC 64). While down, note-offs are deferred and
    /// voices hold their sustain stage; lifting releases every held voice.
    pub fn set_sustain(&mut self, down: bool) {
        self.sustain = down;
        if !down {
            for v in self.voices.iter_mut() {
                if v.active && v.sustained && !v.key_held {
                    v.sustained = false;
                    v.note_off();
                }
            }
        }
    }

    /// True while the sustain pedal (CC 64) is latched down.
    pub fn sustain_down(&self) -> bool {
        self.sustain
    }

    /// Mod wheel (CC 1), normalized 0.0..=1.0. Adds up to +50 cents of LFO
    /// pitch depth and +0.5 of AMD depth (on AMS-enabled operators only),
    /// on top of the patch's own LFO settings.
    pub fn set_mod_wheel(&mut self, value: f32) {
        self.mod_wheel = value.clamp(0.0, 1.0);
    }

    /// Global pitch bend (semitones). MIDI full-scale deflection maps to
    /// ±BEND_RANGE_SEMITONES (±2); the setter itself accepts any range.
    pub fn set_bend(&mut self, semitones: f32) {
        for v in self.voices.iter_mut() {
            v.bend = semitones;
        }
    }

    /// All-sounds-off (MIDI CC 123) and panic (CC 124): release everything.
    pub fn all_notes_off(&mut self) {
        // Panic: stop every voice and reset the pedal latch, so a stuck or
        // spuriously latched CC64 cannot keep deferring note-offs forever.
        self.sustain = false;
        for v in self.voices.iter_mut() {
            if v.active && (v.key_held || v.sustained) {
                v.sustained = false;
                v.note_off();
            }
        }
    }

    /// Number of active voices.
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    /// True when any voice still has its key held (not yet in release).
    pub fn any_held(&self) -> bool {
        self.voices.iter().any(|v| v.active && v.key_held)
    }

    /// Number of voices with their key still held (not yet released).
    /// A nonzero count with no GUI/MIDI input means note-offs were lost.
    pub fn held_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active && v.key_held).count()
    }

    /// Render `frames` stereo samples into `out` (length `frames * 2`).
    /// Mono is upmixed to both channels.
    pub fn render(&mut self, out: &mut [f32], sample_rate: f32) {
        self.sample_rate = sample_rate;
        let frames = out.len() / 2;
        if frames == 0 {
            return;
        }
        // Master volume from the atomic mirror (no lock on the audio
        // thread), linearly ramped across each block from the previous
        // block's value so volume drags glide instead of stepping.
        let cur_vol = volume_taper(self.master_volume.load(Ordering::Relaxed));
        // Reverb parameters from the same atomic-mirror pattern: read
        // once per render, never per sample.
        let rev_mix = self.reverb_mix.load(Ordering::Relaxed);
        let rev_decay = self.reverb_decay.load(Ordering::Relaxed);
        let rev_damp = self.reverb_damp.load(Ordering::Relaxed);
        let cho_mix = self.chorus_mix.load(Ordering::Relaxed);
        for s in out.iter_mut() {
            *s = 0.0;
        }
        self.scratch.resize(BLOCK_SAMPLES, 0.0);
        let scratch = &mut self.scratch;
        let mut pos = 0usize;
        while pos < frames {
            let n = (frames - pos).min(BLOCK_SAMPLES);
            scratch.fill(0.0);
            for vi in 0..self.voices.len() {
                let v = &mut self.voices[vi];
                if !v.active {
                    continue;
                }
                v.render_block(&mut scratch[..n], &self.wave_tables, sample_rate, self.mod_wheel);
                // Recycle the voice only after its release tail has faded:
                // ix == 4 parks the envelopes at the release target (non-zero
                // for presets with level4 > 0), which render_block fades to
                // zero over one block; prev_gain reaching ~0 means the fade
                // is complete and deactivating cannot click.
                if !v.carrier_active()
                    && v
                        .algorithm
                        .carriers
                        .iter()
                        .enumerate()
                        .all(|(i, &c)| !c || v.prev_gain[i].abs() < 1e-7)
                {
                    v.active = false;
                }
                // Subtle pitch-anchored stereo spread: low notes sit left,
                // high notes right, so chords keep a natural width instead
                // of the old alternating L/R voice slots.
                let pan = ((v.note as f32 - 60.0) / 48.0).clamp(-1.0, 1.0) * PAN_DEPTH;
                for i in 0..n {
                    out[(pos + i) * 2] += scratch[i] * (1.0 - pan);
                    out[(pos + i) * 2 + 1] += scratch[i] * (1.0 + pan);
                }
            }
            // Stereo chorus, room reverb, master volume, soft saturator and
            // per-channel DC blocker: the chorus widens the raw stereo sum
            // first, the reverb then hears the widened image, and both run
            // BEFORE the volume ramp, the saturator and the DC blocker, so
            // tails stay soft-limited and DC-free. mix == 0 bypasses each
            // effect bit-exactly (the dry pair passes through untouched).
            for i in 0..n {
                let (cl, cr) = self.chorus.process(
                    out[(pos + i) * 2],
                    out[(pos + i) * 2 + 1],
                    cho_mix,
                    sample_rate,
                );
                let (rl, rr) = self.reverb.process(
                    cl,
                    cr,
                    rev_mix,
                    rev_decay,
                    rev_damp,
                    sample_rate,
                );
                let t = (i as f32 + 1.0) / n as f32;
                let v = self.prev_vol + (cur_vol - self.prev_vol) * t;
                let l = (rl * v).tanh();
                let r = (rr * v).tanh();
                out[(pos + i) * 2] = dc_block(&mut self.dc[0], l);
                out[(pos + i) * 2 + 1] = dc_block(&mut self.dc[1], r);
            }
            self.prev_vol = cur_vol;
            pos += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dx7::patch::OperatorPatch;

    fn audible_patch() -> Patch {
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
    fn note_on_activates_voice() {
        let mut e = Engine::new(Patch::default());
        assert_eq!(e.active_voices(), 0);
        e.note_on(60, 100);
        assert_eq!(e.active_voices(), 1);
    }

    #[test]
    fn renders_non_silent_audio() {
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 4410 * 2];
        e.render(&mut buf, 44100.0);
        let peak = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(peak > 0.01, "expected audible output, peak was {peak}");
    }

    #[test]
    fn long_sustain_keeps_tail_clean() {
        // 120 s of musical time at a reduced sample rate: without phase
        // wrapping the oscillator phase would outrun f32 precision (~2^18 rad)
        // and the late tail would degrade into quantization noise.
        let mut p = audible_patch();
        p.volume = 99;
        let mut e = Engine::new(p);
        e.note_on(60, 127);
        let rate = 4000.0;
        let n = (120.0 * rate) as usize;
        let mut buf = vec![0.0f32; n * 2];
        e.render(&mut buf, rate);
        let last = &buf[buf.len() - 8000..];
        let peak = last.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        // Volume 99 = full under the squared taper; the sustained L3 target
        // still renders a clearly audible tail.
        assert!(peak.is_finite() && peak > 0.005, "late tail degraded: peak {peak}");
        assert!(peak <= 1.5, "output out of range: {peak}");
    }

    #[test]
    fn note_off_releases() {
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        e.note_off(60);
        let v = &e.voices[0];
        assert!(!v.key_held);
        assert!(v.envs.iter().any(|o| o.in_release()));
    }

    #[test]
    fn voice_stealing_caps_at_polyphony() {
        let mut e = Engine::new(audible_patch());
        for n in 0..20u8 {
            e.note_on(60 + n, 100);
        }
        assert_eq!(e.active_voices(), POLYPHONY);
    }

    #[test]
    fn steal_prefers_releasing_over_pedal_sustained() {
        let mut e = Engine::new(audible_patch());
        // Fill every slot with a held note.
        for n in 0..POLYPHONY as u8 {
            e.note_on(48 + n, 100);
        }
        // Release the upper half normally (plain releasing voices)…
        for n in 8..POLYPHONY as u8 {
            e.note_off(48 + n);
        }
        // …then latch the pedal and release the lower half: those voices
        // are key-released but pedal-sustained.
        e.set_sustain(true);
        for n in 0..8u8 {
            e.note_off(48 + n);
        }
        assert!(e.voices[0].sustained && !e.voices[0].key_held);
        assert!(!e.voices[8].sustained && !e.voices[8].key_held);
        // A new note must steal a plain releasing voice — never a member
        // of the pedal-sustained chord (slot 0 here).
        e.note_on(72, 100);
        assert!(e.voices[0].active && e.voices[0].note == 48 && e.voices[0].sustained);
        // The stolen slot is the oldest plain-releasing voice (slot 8).
        assert_eq!(e.voices[8].note, 72);
    }

    #[test]
    fn stealing_prefers_oldest_releasing_voice_over_lowest_slot() {
        let mut e = Engine::new(audible_patch());
        for n in 0..POLYPHONY as u8 {
            e.note_on(48 + n, 100);
        }
        for n in 8..POLYPHONY as u8 {
            e.note_off(48 + n);
        }
        // Make the LOW slot the newest and the high slot the oldest release:
        // stealing by age must pick slot 9, not the lowest index (slot 8).
        e.voices[8].started_at = 100;
        e.voices[9].started_at = 1;
        e.note_on(72, 100);
        assert_eq!(e.voices[9].note, 72, "stole the wrong voice by age");
        assert_eq!(e.voices[8].note, 56, "newer release was stolen instead");
    }

    #[test]
    fn release_tail_fades_to_silence_before_recycling() {
        // Non-zero release target (POLY PAD leaves level4 = 27 → a ≈ -48 dB
        // residual): the voice must fade that residual to silence over one
        // block before being recycled — never step straight to zero.
        let mut p = audible_patch();
        p.operators[0].level4 = 27;
        let mut e = Engine::new(p);
        let rate = 44100.0;
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 64 * 2];
        e.render(&mut buf, rate); // attack settles
        e.note_off(60);
        // Track the last sample of the last chunk that still carries audio.
        let mut last_audible = 1.0f32;
        for _ in 0..(rate as usize) / 64 {
            e.render(&mut buf, rate);
            if buf.iter().any(|&s| s.abs() > 1e-9) {
                last_audible = buf[buf.len() - 1].abs();
            }
        }
        assert_eq!(e.active_voices(), 0, "voice not recycled after release");
        // The fade lands at silence: the last audible sample is ~0, not the
        // -48 dB residual (which would be a step click on recycling).
        assert!(
            last_audible < 1e-6,
            "release ended with a step: last sample {last_audible}"
        );
    }

    #[test]
    fn all_notes_off_releases_all() {
        let mut e = Engine::new(audible_patch());
        for n in 0..4u8 {
            e.note_on(60 + n, 100);
        }
        e.all_notes_off();
        assert!(e.voices.iter().all(|v| !v.key_held));
    }

    #[test]
    fn sustain_pedal_defers_note_off() {
        let mut e = Engine::new(audible_patch());
        e.set_sustain(true);
        e.note_on(60, 100);
        e.note_off(60);
        // Key released but pedal down: the voice holds its sustain stage.
        let v = &e.voices[0];
        assert!(v.active && !v.key_held && v.sustained);
        assert!(!v.envs.iter().any(|o| o.in_release()));
        // Lifting the pedal releases it.
        e.set_sustain(false);
        assert!(!e.sustain_down());
        let v = &e.voices[0];
        assert!(v.envs.iter().any(|o| o.in_release()));
    }

    #[test]
    fn all_notes_off_clears_sustain_latch() {
        // A stuck/spurious CC64 must not be able to defer note-offs forever:
        // panic (all-notes-off) resets the pedal latch.
        let mut e = Engine::new(audible_patch());
        e.set_sustain(true);
        e.note_on(60, 100);
        e.note_off(60);
        assert!(e.sustain_down());
        e.all_notes_off();
        assert!(!e.sustain_down());
        // After the panic, a plain note-off releases normally again.
        e.note_on(61, 100);
        e.note_off(61);
        assert!(e.voices.iter().any(|v| v.envs.iter().any(|o| o.in_release())));
    }

    #[test]
    fn mod_wheel_clamps_to_unit_range() {
        let mut e = Engine::new(Patch::default());
        e.set_mod_wheel(-1.0);
        assert_eq!(e.mod_wheel, 0.0);
        e.set_mod_wheel(2.0);
        assert_eq!(e.mod_wheel, 1.0);
        // Panic does NOT reset the wheel: it is a continuous controller and
        // its physical position persists (like hardware).
        e.set_mod_wheel(0.5);
        e.all_notes_off();
        assert_eq!(e.mod_wheel, 0.5);
    }

    #[test]
    fn mod_wheel_adds_vibrato_on_top_of_patch() {
        // The wheel must be audible even on a patch with lfo_pmd == 0:
        // it adds up to +50 cents of LFO pitch depth.
        let mut p = audible_patch();
        p.lfo_speed = 99; // ~10 Hz LFO
        p.lfo_delay = 0;
        let rate = 44100.0;

        let mut e_off = Engine::new(p.clone());
        e_off.note_on(60, 100);
        let mut buf_off = vec![0.0f32; 4410 * 2];
        e_off.render(&mut buf_off, rate);

        let mut e_on = Engine::new(p.clone());
        e_on.set_mod_wheel(1.0);
        e_on.note_on(60, 100);
        let mut buf_on = vec![0.0f32; 4410 * 2];
        e_on.render(&mut buf_on, rate);

        assert_ne!(buf_off, buf_on, "mod wheel had no effect on the render");
        // Both stay in range: the AMD path clamps its base at 1.0.
        assert!(buf_on.iter().all(|s| s.abs() <= 1.5));
        // Wheel = 0 is byte-identical to the un-touched engine (no drift).
        let mut e_zero = Engine::new(p);
        e_zero.set_mod_wheel(0.0);
        e_zero.note_on(60, 100);
        let mut buf_zero = vec![0.0f32; 4410 * 2];
        e_zero.render(&mut buf_zero, rate);
        assert_eq!(buf_off, buf_zero);
    }

    #[test]
    fn pitch_bend_renders() {
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        e.set_bend(12.0); // +1 octave
        let mut buf = vec![0.0f32; 4410 * 2];
        e.render(&mut buf, 44100.0);
        assert!(buf.iter().any(|&s| s != 0.0));
    }

    #[test]
    fn silent_voices_produce_silence() {
        let mut p = audible_patch();
        // Push every envelope level to silence (0).
        for op in p.operators.iter_mut() {
            op.level1 = 0;
            op.level2 = 0;
            op.level3 = 0;
            op.level4 = 0;
        }
        let mut e = Engine::new(p);
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 2205 * 2];
        e.render(&mut buf, 44100.0);
        let peak = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(peak < 0.02, "expected near-silence, peak was {peak}");
    }

    #[test]
    fn krs_makes_high_notes_decay_faster() {
        // rate_scaling 7: the KRS offset is (7·(note/3 − 7)) >> 3 microsteps
        // added to every segment qrate — C2 (note 36) gets +4, C6 (note 84)
        // gets +18. With rate2 = 40 both stay under the qrate cap (63), so
        // C6's decay segment runs ~10x faster and parks at level3 while C2
        // is still sliding down.
        let mut p = audible_patch();
        for op in p.operators.iter_mut() {
            op.rate_scaling = 7;
            op.rate2 = 40;
        }
        let rate = 44100.0;
        let render = |note: u8| {
            let mut e = Engine::new(p.clone());
            e.note_on(note, 100);
            let mut buf = vec![0.0f32; rate as usize * 2];
            e.render(&mut buf, rate);
            buf
        };
        let lo = render(36); // C2
        let hi = render(84); // C6
        // RMS over the decay window (attack is a near-instant jump at these
        // rates; both voices are in the L2→L3 slide well before 0.25 s).
        let rms = |b: &[f32]| {
            let (mut sum, mut n) = (0.0f64, 0usize);
            for s in b[11025..].chunks_exact(2) {
                sum += (s[0] as f64) * (s[0] as f64);
                n += 1;
            }
            (sum / n as f64).sqrt() as f32
        };
        let (rms_lo, rms_hi) = (rms(&lo), rms(&hi));
        assert!(rms_lo > 0.0 && rms_hi > 0.0, "decay window silent: {rms_lo} / {rms_hi}");
        assert!(rms_hi < rms_lo * 0.9, "KRS 7 did not speed up C6's decay: {rms_hi} vs {rms_lo}");
    }

    #[test]
    fn kls_right_depth_darkens_high_notes_without_silencing_them() {
        // UI 18 star routing: OP1 is the only carrier; OP2/OP3/OP4 feed it
        // directly. OP2 is the modulator with -LIN KLS (bp 43, depth 50):
        // at C6 (hinge = 43 + 17 = 60, 24 semitones above) the offset is
        // -(8·50·329)>>12 = -32 level units → the modulator runs 16x shallower,
        // the spectrum loses its sidebands. The carrier has no KLS, so its
        // envelope — and hence the voice volume — is untouched.
        let mut p = audible_patch();
        p.algorithm = 17;
        p.feedback = 0;
        // Silence every operator except the carrier (idx 0) and modulator (idx 1).
        for op in p.operators.iter_mut().skip(2) {
            op.level1 = 0;
            op.level2 = 0;
            op.level3 = 0;
            op.level4 = 0;
        }
        p.operators[1] = OperatorPatch {
            freq_coarse: 3,
            freq_fine: 0,
            detune: 0,
            waveform: 1,
            output_level: 99,
            rate1: 90,
            rate2: 50,
            rate3: 50,
            rate4: 50,
            level1: 85,
            level2: 60,
            level3: 45,
            level4: 0,
            velocity: 0,
            ams: 0,
            rate_scaling: 0,
            kls_breakpoint: 43,
            kls_left_depth: 0,
            kls_right_depth: 0, // set per engine below
            kls_left_curve: 0,
            kls_right_curve: 0, // 0 = -LIN
            fixed_freq_hz: 0.0,
        };
        let rate = 44100.0;
        let render = |depth: u8, note: u8| {
            let mut q = p.clone();
            q.operators[1].kls_right_depth = depth;
            let mut e = Engine::new(q);
            e.note_on(note, 100);
            let mut buf = vec![0.0f32; (rate as usize) / 2 * 2];
            e.render(&mut buf, rate);
            buf
        };
        // ZCR on the left channel only, past the attack transient.
        let zcr = |buf: &[f32]| {
            let mut z = 0usize;
            let mut prev = buf[2205 * 2] >= 0.0;
            for s in buf[2205 * 2..].chunks_exact(2).skip(1) {
                let now = s[0] >= 0.0;
                if now != prev {
                    z += 1;
                }
                prev = now;
            }
            z
        };
        let peak = |buf: &[f32]| buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));

        let dry = render(0, 84);
        let kls = render(50, 84);
        let (z_dry, z_kls) = (zcr(&dry), zcr(&kls));
        assert!(z_dry > 0 && z_kls > 0, "render silent");
        assert!(
            z_kls < z_dry,
            "KLS did not darken C6: zcr {z_kls} vs dry {z_dry}"
        );
        // Carrier volume survives: the KLS version stays clearly audible.
        let (p_dry, p_kls) = (peak(&dry), peak(&kls));
        assert!(p_kls > 0.01, "KLS silenced C6: peak {p_kls}");
        assert!(p_kls > p_dry * 0.5, "KLS crushed C6 volume: {p_kls} vs {p_dry}");

        // Below the hinge the curve is inert: at C4 (offset = 60 − 43 − 17 = 0)
        // depth 0 and depth 50 render byte-identically.
        assert_eq!(render(0, 60), render(50, 60), "KLS leaked below the breakpoint hinge");
    }

    #[test]
    fn set_patch_live_swaps() {
        let mut e = Engine::new(Patch::default());
        let mut p2 = audible_patch();
        p2.name = "CHANGED".into();
        e.set_patch(p2.clone());
        assert_eq!(e.current_patch().name, "CHANGED");
        // New notes use the new patch.
        e.note_on(60, 100);
        assert_eq!(e.voices.iter().find(|v| v.active).unwrap().patch.name, "CHANGED");
    }

    #[test]
    fn voice_is_recycled_after_release() {
        // level4 = 0: after release the envelope dies and the voice is recycled.
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        e.note_off(60);
        let mut buf = vec![0.0f32; 44100 * 2];
        e.render(&mut buf, 44100.0);
        let max_active = e
            .voices
            .iter()
            .fold(0usize, |m, v| m.max(v.active as usize));
        assert_eq!(max_active, 0, "voice should have been recycled");
    }

    #[test]
    fn osc_key_sync_gives_identical_consecutive_attacks() {
        // Key sync on (the default): a restrike must render bit-identically
        // to the first attack — the oscillators restart from phase 0 on
        // every note-on. The 2 s tail lets the release complete, the voice
        // recycle and the DC blocker decay back to exactly zero, so the
        // second attack starts from the same engine state as the first.
        let rate = 44100.0;
        let mut tail = vec![0.0f32; (rate as usize) * 2 * 2];
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        let mut buf1 = vec![0.0f32; 4410 * 2];
        e.render(&mut buf1, rate);
        e.note_off(60);
        e.render(&mut tail, rate);
        e.note_on(60, 100); // restrike the same voice
        let mut buf2 = vec![0.0f32; 4410 * 2];
        e.render(&mut buf2, rate);
        assert_eq!(buf1, buf2, "osc_key_sync: consecutive attacks differ");

        // Key sync off: the oscillators free-run across the restrike — the
        // second attack starts mid-waveform from the carried-over phases
        // and differs from the first.
        let mut p = audible_patch();
        p.osc_key_sync = false;
        let mut e2 = Engine::new(p);
        e2.note_on(60, 100);
        let mut b1 = vec![0.0f32; 4410 * 2];
        e2.render(&mut b1, rate);
        e2.note_off(60);
        e2.render(&mut tail, rate);
        e2.note_on(60, 100);
        let mut b2 = vec![0.0f32; 4410 * 2];
        e2.render(&mut b2, rate);
        assert_ne!(b1, b2, "osc_key_sync off should free-run the phases");
    }

    #[test]
    fn output_level_below_full_lets_plus_lin_kls_boost_high_notes() {
        // +LIN KLS above the C4 hinge (breakpoint 43, depth 50 -> +32 level
        // units at C6) only does something when the operator has headroom
        // below the 127 ceiling. At output_level 99 the outlevel is already
        // clamped at 127: the curve boosts nothing. At output_level 85 the
        // C6 outlevel climbs 113 -> 127 (+448 microsteps -> 2^1.75 ≈ 3.4x
        // gain), so the high note is measurably louder relative to its own
        // low note than the clamped case.
        let mut p = Patch::default();
        p.algorithm = 15; // UI 16: OP1 is the only carrier
        p.feedback = 0;
        p.volume = 80;
        // Silence every operator except the carrier so the level ratio is
        // measured in isolation.
        for op in p.operators.iter_mut().skip(1) {
            op.level1 = 0;
            op.level2 = 0;
            op.level3 = 0;
            op.level4 = 0;
        }
        p.operators[0].freq_coarse = 1;
        p.operators[0].rate1 = 90;
        p.operators[0].rate2 = 50;
        p.operators[0].rate3 = 50;
        p.operators[0].rate4 = 50;
        // Flat sustain (L1 = L2 = L3): the envelope parks at the attack
        // target, so the C6/C4 gain ratio is the constant outlevel offset
        // (2^(448/256) ≈ 3.4x) across the whole measurement window.
        p.operators[0].level1 = 89;
        p.operators[0].level2 = 89;
        p.operators[0].level3 = 89;
        p.operators[0].level4 = 0;
        p.operators[0].kls_breakpoint = 43;
        p.operators[0].kls_right_depth = 50;
        p.operators[0].kls_right_curve = 3; // +LIN

        let rate = 44100.0;
        // RMS over the 0.1..0.5 s window, both channels in energy (the
        // pitch-anchored pan differs per note; total energy does not).
        let rms_at = |output_level: u8, note: u8| {
            let mut q = p.clone();
            q.operators[0].output_level = output_level;
            let mut e = Engine::new(q);
            e.note_on(note, 100);
            let mut buf = vec![0.0f32; (rate as usize) / 2 * 2]; // 0.5 s
            e.render(&mut buf, rate);
            let a = ((0.1 * rate) as usize) * 2;
            let sum: f64 = buf[a..]
                .chunks_exact(2)
                .map(|c| (c[0] as f64) * (c[0] as f64) + (c[1] as f64) * (c[1] as f64))
                .sum();
            (sum / (buf[a..].len() / 2) as f64).sqrt() as f32
        };

        let r99_low = rms_at(99, 60);
        let r99_high = rms_at(99, 84);
        let r85_low = rms_at(85, 60);
        let r85_high = rms_at(85, 84);
        assert!(r85_low > 0.01 && r99_low > 0.01, "test premise: renders silent");
        // At full output level the +LIN curve is clamped: no boost.
        assert!(
            (r99_high / r99_low - 1.0).abs() < 0.05,
            "output_level 99 should not boost C6: {r99_high} vs {r99_low}"
        );
        // Below full level the same curve lifts the high note ~3.4x.
        assert!(
            r85_high > r85_low * 2.0,
            "+LIN KLS did not boost C6 at output_level 85: {r85_high} vs {r85_low}"
        );
    }

    #[test]
    fn reverb_mix_zero_renders_bit_identical_to_dry() {
        // audible_patch() carries the serde defaults: reverb_mix 0 is the
        // FDN bypass — the dry pair passes through untouched and no state
        // is read or written, so this render is bit-identical to a
        // pre-reverb engine. (The golden checksum test in tests/render.rs
        // pins that globally for the neutral path.)
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 4410 * 2];
        e.render(&mut buf, 44100.0);
        assert!(buf.iter().any(|&s| s != 0.0), "dry render silent");
        // The bypass must leave the network untouched: lines, positions
        // and damping states all still zero.
        assert!(e.reverb.is_clear());
    }

    #[test]
    fn reverb_mix_40_leaves_a_decaying_finite_tail() {
        let mut p = audible_patch();
        p.reverb_mix = 40;
        p.reverb_decay = 99; // worst-case feedback: must not blow up
        p.reverb_damp = 45;
        // Fast release so the dry note is gone well before the tail
        // windows: what remains is pure reverb.
        p.operators[0].rate4 = 90;
        let mut e = Engine::new(p);
        e.note_on(60, 100);
        let mut hit = vec![0.0f32; (44100 / 10) * 2]; // 0.1 s attack
        e.render(&mut hit, 44100.0);
        e.note_off(60);
        let mut tail = vec![0.0f32; 44100 * 2 * 2]; // 2 s stereo tail
        e.render(&mut tail, 44100.0);
        // Strictly finite: zero NaN/Inf anywhere in the tail.
        assert!(tail.iter().all(|s| s.is_finite()), "reverb tail has NaN/Inf");
        // Audible and decaying: the second half carries less energy than
        // the first, but not zero.
        let energy = |a: usize, b: usize| -> f64 {
            tail[a..b].iter().map(|s| (*s as f64) * (*s as f64)).sum()
        };
        let e1 = energy(0, 44100 * 2);
        let e2 = energy(44100 * 2, 44100 * 4);
        assert!(e1 > 1e-5, "tail inaudible: {e1}");
        assert!(e2 < e1, "tail not decaying: {e2} vs {e1}");
        assert!(e2 > 1e-7, "tail vanished: {e2}");
        // DC-free and bounded: the master DC blocker and tanh keep the
        // tail sane (no blow-up at decay 99).
        let mean: f64 = tail.iter().map(|s| *s as f64).sum::<f64>() / tail.len() as f64;
        assert!(mean.abs() < 0.01, "tail has a DC offset: {mean}");
        let peak = tail.iter().cloned().fold(0.0f32, f32::max);
        assert!(peak <= 1.0, "tail exceeds full scale: {peak}");
    }

    #[test]
    fn chorus_mix_zero_renders_bit_identical_to_dry() {
        // audible_patch() carries the serde default: chorus_mix 0 is the
        // chorus bypass — the dry pair passes through untouched and no
        // state is read or written, so the render is bit-identical to a
        // pre-chorus engine. (The golden checksum test in tests/render.rs
        // pins that globally for the neutral path.)
        let mut e = Engine::new(audible_patch());
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 4410 * 2];
        e.render(&mut buf, 44100.0);
        assert!(buf.iter().any(|&s| s != 0.0), "dry render silent");
        // The bypass must leave the chorus untouched: buffer, write head
        // and LFO phase all still zero.
        assert!(e.chorus.is_clear());
        // Sanity: the knob is wired — an active-chorus render of the same
        // patch differs from the dry one.
        let mut p2 = audible_patch();
        p2.chorus_mix = 99;
        let mut e2 = Engine::new(p2);
        e2.note_on(60, 100);
        let mut buf2 = vec![0.0f32; 4410 * 2];
        e2.render(&mut buf2, 44100.0);
        assert_ne!(buf, buf2, "chorus_mix had no effect on the render");
    }

    #[test]
    fn chorus_mix_40_creates_measurable_stereo_width() {
        // A single centered note: the engine's pitch-anchored pan puts it
        // at pan 0, so the dry render is bit-mono (L == R sample for
        // sample). Chorus 40 reads the delay line through a quadrature
        // sine pair (sin / cos of one 0.45 Hz LFO), so the channels
        // separate — measurable width, strictly finite and bounded.
        let mut p = audible_patch();
        p.chorus_mix = 40;
        let mut e = Engine::new(p);
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 44100 * 2]; // 1 s
        e.render(&mut buf, 44100.0);
        assert!(buf.iter().all(|s| s.is_finite()), "chorus render has NaN/Inf");
        // Width over the 0.2..0.9 s window (mean |L - R|).
        let a = ((0.2 * 44100.0) as usize) * 2;
        let b = ((0.9 * 44100.0) as usize) * 2;
        let width: f64 = buf[a..b]
            .chunks_exact(2)
            .map(|c| ((c[0] - c[1]) as f64).abs())
            .sum::<f64>()
            / ((b - a) / 2) as f64;
        assert!(
            width > 1e-4,
            "chorus did not widen the image: mean |L-R| {width}"
        );
        // Bounded: tanh + DC blocker keep the render at or under full
        // scale (the dry dip leaves headroom for the wet pair).
        let peak = buf.iter().cloned().fold(0.0f32, f32::max);
        assert!(peak <= 1.05, "chorus render exceeds full scale: {peak}");
    }

    #[test]
    fn peg_level_mapping_is_centered_and_bounded() {
        // 50 is exactly neutral.
        assert_eq!(peg_cents_at(50.0), 0.0);
        // Fine around the center: a 2-level deviation moves ~20 cents
        // (the hammer-stretch / attack-scoop region).
        let up = peg_cents_at(52.0);
        let down = peg_cents_at(48.0);
        assert!(up > 10.0 && up < 30.0, "level 52 -> {up} cents");
        assert!(down < -10.0 && down > -30.0, "level 48 -> {down} cents");
        // Extremes reach +/-24 semitones.
        assert!((peg_cents_at(0.0) + 2400.0).abs() < 1e-3, "level 0 floor");
        assert!((peg_cents_at(99.0) - 2400.0).abs() < 1e-3, "level 99 ceiling");
        // Monotonic across the whole range.
        let mut prev = f32::NEG_INFINITY;
        for l in 0..=99u8 {
            let c = peg_cents_at(l as f32);
            assert!(c >= prev, "level {l} breaks monotonicity");
            assert!(c.abs() <= 2400.0, "level {l} exceeds +/-2400 cents");
            prev = c;
        }
    }

    #[test]
    fn peg_neutral_levels_render_bit_identical_and_active_peg_moves_pitch() {
        let render = |p: Patch| {
            let mut e = Engine::new(p);
            e.note_on(60, 100);
            let mut buf = vec![0.0f32; 4410 * 2];
            e.render(&mut buf, 44100.0);
            buf
        };
        // Neutral levels with SLOW rates: the rates alone must never move
        // the pitch — the render is bit-identical to the default (fast
        // rates, neutral levels) patch, which is the pre-PEG behavior.
        let mut slow = audible_patch();
        slow.peg_rates = [20, 20, 20, 20];
        slow.peg_levels = [50, 50, 50, 50];
        let a = render(slow);
        let b = render(audible_patch());
        assert_eq!(a, b, "neutral PEG levels must render bit-identically");
        // An active PEG (wild L1/L2 excursion) must change the render:
        // the wiring is live, not decorative.
        let mut active = audible_patch();
        active.peg_rates = [90, 60, 99, 99];
        active.peg_levels = [20, 80, 50, 50];
        let c = render(active);
        assert_ne!(b, c, "active PEG had no effect on the render");
        assert!(c.iter().all(|s| s.is_finite()), "PEG render has NaN/Inf");
    }

    #[test]
    fn peg_strike_stretch_rises_on_attack() {
        // The bank's hammer stretch: level L1 = 51 at rate 96. One sample
        // into the note the PEG level must already sit above neutral —
        // the stretch rides the attack, then settles back through R2.
        let mut p = audible_patch();
        p.peg_rates = [96, 78, 99, 99];
        p.peg_levels = [51, 50, 50, 50];
        let mut e = Engine::new(p);
        e.note_on(60, 100);
        let mut buf = vec![0.0f32; 2]; // one frame == one 1-sample block
        e.render(&mut buf, 44100.0);
        assert!(
            e.voices[0].peg.level > 50.0,
            "strike stretch did not rise: level {}",
            e.voices[0].peg.level
        );
        // And it settles back to neutral once the chain completes.
        let mut buf2 = vec![0.0f32; 44100 * 2];
        e.render(&mut buf2, 44100.0);
        assert!(
            (e.voices[0].peg.level - 50.0).abs() < 0.01,
            "strike stretch did not settle: level {}",
            e.voices[0].peg.level
        );
    }

    #[test]
    fn fixed_freq_operator_locks_to_absolute_hz() {
        // A single-carrier tower with every other operator silenced and
        // the carrier locked to 110 Hz: the render must measure ~110 Hz
        // no matter which note is keyed, and pitch bend must not move it.
        let patch = |note_lock: bool| {
            let mut p = audible_patch();
            for op in p.operators.iter_mut().skip(1) {
                op.level1 = 0;
                op.level2 = 0;
                op.level3 = 0;
                op.level4 = 0;
            }
            if note_lock {
                p.operators[0].fixed_freq_hz = 110.0;
            }
            p
        };
        let measure_hz = |note: u8, bend: f32| {
            let mut e = Engine::new(patch(true));
            e.note_on(note, 100);
            if bend != 0.0 {
                e.set_bend(bend);
            }
            // Sanity: the cache carries the absolute increment.
            let v = &e.voices[0];
            assert!(v.fixed_freq[0], "fixed_freq flag not set");
            assert!((v.freq_inc[0] - 110.0 / 44100.0).abs() < 1e-6);
            let rate = 44100.0f32;
            let skip = (0.05 * rate) as usize; // let the attack settle
            let n = (0.5 * rate) as usize;
            let mut buf = vec![0.0f32; n * 2];
            e.render(&mut buf, rate);
            // Consecutive left-channel samples: sign changes / 2 = cycles.
            let left: Vec<f32> = buf.iter().step_by(2).copied().collect();
            let mut crossings = 0usize;
            for w in left[skip..].windows(2) {
                if (w[0] >= 0.0) != (w[1] >= 0.0) {
                    crossings += 1;
                }
            }
            (crossings / 2) as f32 / (0.45f32)
        };
        for (note, bend) in [(60u8, 0.0f32), (96, 0.0), (36, 2.0), (84, -2.0)] {
            let hz = measure_hz(note, bend);
            assert!(
                (hz - 110.0).abs() < 3.0,
                "note {note} bend {bend}: measured {hz} Hz, expected ~110"
            );
        }
        // Ratio mode still tracks the note (the bypass is per-operator).
        let mut e = Engine::new(patch(false));
        e.note_on(60, 100);
        let ratio_inc = e.voices[0].freq_inc[0];
        e.note_on(72, 100);
        let v72 = e.voices.iter().find(|v| v.active && v.note == 72).unwrap();
        assert!(
            (v72.freq_inc[0] / ratio_inc - 2.0).abs() < 1e-4,
            "ratio mode lost note tracking"
        );
    }
}
