//! Per-operator DSP: the dexed-faithful envelope generator, waveform lookup,
//! LFO and the per-voice oscillator state used by the engine.
//!
//! The envelope ports the reference dexed behaviour (`env.cc` /
//! `dexed-py`'s `graph.py`) exactly: levels in Q16 fixed point, the
//! exponential attack ramp with the 1716<<16 jump, the `scaleoutlevel`
//! table and the `(actuallevel<<6) + outlevel - 4256` target formula, and a
//! per-block (64-sample) evaluation cadence. Amplitude is `2^(level/2^24 - 14)`
//! in the same fixed-point spirit. Input level polarity: 0 = silent,
//! 99 = full amplitude (the DX7 convention).

use super::patch::{OperatorPatch, Patch};

/// DX7 block size (samples per envelope/LFO evaluation).
pub const BLOCK_SAMPLES: usize = 64;

/// Scale output level (0..=99, 0 = silent, 99 = full) to its internal
/// representation: `28 + level` above 19, else the levellut.
pub fn scale_outlevel(outlevel: u8) -> i32 {
    let o = outlevel.min(99);
    if o >= 20 {
        28 + o as i32
    } else {
        LEVEL_LUT[o as usize] as i32
    }
}

/// Levellut for levels 0..19 (dexed env.cc).
const LEVEL_LUT: [u8; 20] = [
    0, 5, 9, 13, 17, 20, 23, 25, 27, 29, 31, 33, 35, 37, 39, 41, 42, 43, 45, 46,
];

/// Keyboard-level-scaling offset used in the target formula.
const OUTLEVEL_OFFSET: i32 = 4256;

/// Floor for the envelope target level (Q0 microsteps).
const MIN_TARGET_LEVEL: i32 = 16;

/// Scale key velocity (0..=127, depth 0..=7) to the outlevel contribution in
/// microsteps (dexed dx7note.cc / graph.py `_scale_velocity`).
pub fn scale_velocity(velocity: i32, sensitivity: u8) -> i32 {
    let clamped = velocity.clamp(0, 127);
    let vel_value = VELOCITY_DATA[(clamped >> 1) as usize] as i32 - 239;
    let depth = sensitivity.min(7) as i32;
    ((depth * vel_value + 7) >> 3) << 4
}

/// Velocity data table from the dexed reference (`velocity_data[64]`).
/// Maps note velocity (0..=127) → a value in 0..=255.
pub const VELOCITY_DATA: [u8; 64] = [
    0, 70, 86, 97, 106, 114, 121, 126, 132, 138, 142, 148, 152, 156, 160, 163,
    166, 170, 173, 174, 178, 181, 184, 186, 189, 190, 194, 196, 198, 200, 202,
    205, 206, 209, 211, 214, 216, 218, 220, 222, 224, 225, 227, 229, 230, 232,
    233, 235, 237, 238, 240, 241, 242, 243, 244, 246, 246, 248, 249, 250, 251,
    252, 253, 254,
];

/// Keyboard rate scaling (dexed dx7note.cc `ScaleRate`): the envelope qrate
/// offset in microsteps for one note, 0..=27. Higher notes get faster
/// envelope segments; `sensitivity` is the patch's 0..=7 KRS depth.
pub fn scale_rate(note: u8, sensitivity: u8) -> i32 {
    let x = ((note as i32) / 3 - 7).clamp(0, 31);
    let sensitivity = sensitivity.min(7) as i32;
    (sensitivity * x) >> 3
}

/// KLS exponential curve table, verbatim from dexed `exp_scale_data`
/// (33 entries, one per three-semitone group, saturating at 250).
const EXP_SCALE_DATA: [i32; 33] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 14, 16, 19, 23, 27, 33, 39, 47, 56, 66,
    80, 94, 110, 126, 142, 158, 174, 190, 206, 222, 238, 250,
];

/// One side of the keyboard level scaling curve (dexed `ScaleCurve`).
/// `group` is the distance from the breakpoint in three-semitone steps;
/// the result is a signed offset in the `scaleoutlevel` 0..=127 domain
/// (one unit ≈ 0.75 dB). Curves: 0 = -LIN, 1 = -EXP, 2 = +EXP, 3 = +LIN;
/// the -curves (0/1) attenuate away from the breakpoint, +curves boost.
fn scale_curve(group: i32, depth: u8, curve: u8) -> i32 {
    let depth = depth.min(99) as i32;
    let scale = if curve == 0 || curve == 3 {
        // linear
        (group * depth * 329) >> 12
    } else {
        // exponential, table saturates at group 32 like the reference
        let raw = EXP_SCALE_DATA[group.clamp(0, 32) as usize];
        (raw * depth * 329) >> 15
    };
    if curve < 2 {
        -scale
    } else {
        scale
    }
}

/// Keyboard level scaling (dexed dx7note.cc `ScaleLevel`): the signed
/// output-level offset for one note. The breakpoint hinge sits at
/// MIDI note = `breakpoint + 17` (patch byte 43 = C4/MIDI 60), with a
/// three-semitone dead zone centred on the hinge. Returns 0 when both
/// depths are 0, so the neutral default is genuinely neutral. The result
/// is NOT pre-clamped: callers clamp the summed output level (dexed does
/// `scaleoutlevel + level_scaling` then `min(127)`).
pub fn scale_level(
    note: u8,
    breakpoint: u8,
    left_depth: u8,
    right_depth: u8,
    left_curve: u8,
    right_curve: u8,
) -> i32 {
    let offset = note as i32 - breakpoint as i32 - 17;
    if offset >= 0 {
        scale_curve((offset + 1) / 3, right_depth, right_curve)
    } else {
        scale_curve(-(offset - 1) / 3, left_depth, left_curve)
    }
}

/// Compute the per-operator output level (microsteps) for a given velocity
/// (dexed render loop). The output level is the operator's patch
/// `output_level` (0..=99; the engine passes `op.output_level`, so +KLS
/// curves have headroom to boost even below full level) plus the
/// KVS-scaled velocity contribution. `kls_offset` is the keyboard level
/// scaling offset from [`scale_level`], added in the dexed order:
/// `scaleoutlevel + kls` clamped to 127, shifted <<5, then velocity, then
/// floored at 0 (dx7note.cc `Dx7Note::init`).
pub fn compute_outlevel(
    output_level: u8,
    velocity: u8,
    velocity_sensitivity: u8,
    kls_offset: i32,
) -> i32 {
    let outlevel = (scale_outlevel(output_level) + kls_offset).min(127) << 5;
    (outlevel + scale_velocity(velocity as i32, velocity_sensitivity)).max(0)
}

/// Convert a Q16 envelope level to a linear gain (`2^(level/2^24 - 14)`).
pub fn level_gain(level_q16: i32) -> f32 {
    2.0f32.powf(level_q16 as f32 / 16777216.0 - 14.0)
}

/// LFO speed parameter (0..=99) to Hz (log interpolation over ~0.1..10 Hz).
///
/// Documented approximation of the reference LFO (dexed's fixed-point LFO is
/// in `lfo.cc`; the reference oracle used for Phase B — dexed-py graph.py —
/// does not implement the LFO, so the linearized model is verified
/// independently of the differential harness).
pub fn lfo_speed_to_hz(speed: u8) -> f32 {
    0.1 * 2.0f32.powf((speed.min(99) as f32) / 14.9)
}

/// LFO delay parameter (0..=99) to seconds (0..~4.95 s).
///
/// Documented approximation of the reference delay model (see
/// [`lfo_speed_to_hz`]).
pub fn lfo_delay_to_sec(delay: u8) -> f32 {
    (delay.min(99) as f32) * 0.05
}

/// LFO pitch modulation depth (0..=99) to peak cents (0..~100).
pub fn lfo_pmd_to_cents(pmd: u8) -> f32 {
    (pmd.min(99) as f32) * (100.0 / 99.0)
}

/// Envelope segment rate (0..=99) to speed in level units per second.
///
/// Used ONLY for the TUI envelope silhouette (a display model); the actual
/// generator is the dexed-faithful [`DexedEnvelope`]. Based on the DX7
/// scaling documented in the dexed wiki.
pub fn rate_to_units_per_sec(rate: u8) -> f32 {
    let qrate = ((rate.min(99) as u32) * 41) / 64; // 0..=63
    let speed = 0.2819
        * 2.0f32.powf(qrate as f32 / 4.0)
        * (1.0 + 0.25 * (qrate % 4) as f32);
    speed.max(2.5)
}

/// Envelope target levels and segment speeds for the TUI silhouette (a
/// display approximation of the real generator).
#[derive(Clone, Copy, Debug)]
pub struct EgTargets {
    pub l1: f32,
    pub l2: f32,
    pub l3: f32,
    pub l4: f32,
    /// Segment speeds in level units per second.
    pub s1: f32,
    pub s2: f32,
    pub s3: f32,
    pub s4: f32,
}

impl EgTargets {
    pub fn new(op: &OperatorPatch) -> Self {
        Self {
            l1: op.level1 as f32,
            l2: op.level2 as f32,
            l3: op.level3 as f32,
            l4: op.level4 as f32,
            s1: rate_to_units_per_sec(op.rate1),
            s2: rate_to_units_per_sec(op.rate2),
            s3: rate_to_units_per_sec(op.rate3),
            s4: rate_to_units_per_sec(op.rate4),
        }
    }
}

/// The dexed-faithful 4-stage envelope generator (port of `env.cc`).
///
/// Semantics: levels are Q16 integers (`level << 16`); the gain is
/// `2^(level/2^24 - 14)`; segments advance when the target is reached; the
/// release segment is entered via `keydown(false)`.
#[derive(Clone, Debug)]
pub struct DexedEnvelope {
    /// Segment rates (attack, decay, sustain, release).
    pub rates: [u8; 4],
    /// Segment levels (split points: 1 = attack target, 2 = decay target,
    /// 3 = sustain target, 4 = release end).
    pub levels: [u8; 4],
    /// Output level (microsteps) baked in per operator.
    pub outlevel: i32,
    /// Rate scaling from keyboard dynamics (0 in this synth).
    pub rate_scaling: i32,
    /// Current level, Q16.
    pub level: i32,
    /// Target level, Q16.
    pub targetlevel: i32,
    /// True when ramping up toward the target.
    pub rising: bool,
    /// Current segment (0 = attack, 1 = decay, 2 = sustain, 3 = release,
    /// 4 = finished).
    pub ix: u8,
    /// Key held state (true = attack/sustain engages the attack segment).
    pub down: bool,
    /// True once `init` was called.
    pub initialised: bool,
    /// Per-block increment (Q16·Δ per getsample call).
    pub inc: i32,
    /// Sample-rate multiplier for `inc` (Q24).
    sr_multiplier: i32,
}

impl DexedEnvelope {
    pub fn new() -> Self {
        Self {
            rates: [99, 99, 99, 99],
            levels: [99, 99, 99, 0],
            outlevel: 0,
            rate_scaling: 0,
            level: 0,
            targetlevel: 0,
            rising: false,
            ix: 0,
            down: true,
            initialised: false,
            inc: 0,
            sr_multiplier: 1 << 24,
        }
    }

    /// Initialize the envelope for a note-on.
    pub fn init(
        &mut self,
        rates: [u8; 4],
        levels: [u8; 4],
        outlevel: i32,
        rate_scaling: i32,
        sample_rate: f32,
    ) {
        self.rates = rates;
        self.levels = levels;
        self.outlevel = outlevel;
        self.rate_scaling = rate_scaling;
        self.sr_multiplier = (44100.0 / sample_rate.max(1.0) * 16777216.0) as i32;
        self.level = 0;
        self.down = true;
        self.initialised = true;
        self.advance(0);
    }

    /// Live-update the envelope from a patch edit WITHOUT retriggering:
    /// keeps the current level, segment and key state, recomputes the
    /// target and increment for the current segment.
    pub fn update(
        &mut self,
        rates: [u8; 4],
        levels: [u8; 4],
        outlevel: i32,
        rate_scaling: i32,
        sample_rate: f32,
    ) {
        self.rates = rates;
        self.levels = levels;
        self.outlevel = outlevel;
        self.rate_scaling = rate_scaling;
        self.sr_multiplier = (44100.0 / sample_rate.max(1.0) * 16777216.0) as i32;
        self.initialised = true;
        self.advance(self.ix);
    }

    /// Advance to a new segment, recomputing the target and increment.
    fn advance(&mut self, newix: u8) {
        self.ix = newix;
        if newix < 4 {
            let newlevel = self.levels[newix as usize];
            let mut actuallevel = scale_outlevel(newlevel) >> 1;
            actuallevel = (actuallevel << 6) + self.outlevel - OUTLEVEL_OFFSET;
            actuallevel = actuallevel.max(MIN_TARGET_LEVEL);
            self.targetlevel = actuallevel << 16;
            self.rising = self.targetlevel > self.level;

            let mut qrate = ((self.rates[newix as usize] as i32) * 41) >> 6;
            qrate += self.rate_scaling;
            qrate = qrate.min(63);

            let inc = (4 + (qrate & 3)) << (2 + 6 + (qrate >> 2));
            self.inc = ((inc as i64) * (self.sr_multiplier as i64) >> 24) as i32;
        }
    }

    /// Get the current envelope level (Q16) and advance the envelope.
    /// Called once per 64-sample block (DX7 cadence).
    pub fn getsample(&mut self) -> i32 {
        if self.ix < 3 || (self.ix < 4 && !self.down) {
            if self.rising {
                // Attack jump: never start below 1716<<16.
                let jumptarget = 1716 << 16;
                if self.level < jumptarget {
                    self.level = jumptarget;
                }
                self.level += (((17 << 24) - self.level) >> 24) * self.inc;
                if self.level >= self.targetlevel {
                    self.level = self.targetlevel;
                    self.advance(self.ix + 1);
                }
            } else {
                self.level -= self.inc;
                if self.level <= self.targetlevel {
                    self.level = self.targetlevel;
                    self.advance(self.ix + 1);
                }
            }
        }
        self.level
    }

    /// Handle key-down/key-up (advances to attack or release).
    pub fn keydown(&mut self, down: bool) {
        if self.down != down {
            self.down = down;
            self.advance(if down { 0 } else { 3 });
        }
    }

    /// True while the envelope is playing (initialised and not past the
    /// release end, unless the release leaves a non-zero level).
    pub fn is_active(&self) -> bool {
        self.initialised && (self.ix < 4 || self.levels[3] > 0)
    }

    /// True while the release segment is engaged.
    pub fn in_release(&self) -> bool {
        self.ix == 3
    }
}

impl Default for DexedEnvelope {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-voice, per-operator oscillator state.
///
/// See [`super::engine`] for the render loop; the envelope and the
/// block-level gain interpolation live on the voice, not here.
#[derive(Clone, Debug, Default)]
pub struct OperatorState {
    /// Oscillator phase in cycles.
    pub phase: f32,
    /// Current output amplitude after envelope/KVS/AMD (set during render).
    pub out: f32,
}

impl OperatorState {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Waveform lookup tables: 36 waveforms x 1024 samples, plus band-limited
/// octave mips for the three digital timbres.
///
/// Waveform 0 is blank (silent). Waveform 1 is a pure sine — the only
/// waveform the hardware DX7 uses. Waveforms 2..=32 are a deterministic
/// harmonic-series extension (sine plus a few low harmonics) for FM
/// experimentation. Waveforms 33..=35 are sharp digital timbres for the
/// synth bank: 33 saw, 34 square, 35 pulse (25% duty) — all three are
/// band-limited additive reconstructions, not time-domain comparators, and
/// they additionally carry six octave mip levels (32/16/8/4/2/1 harmonics)
/// selected by [`WaveTables::sample_bandlimited`] so upper octaves never
/// alias past Nyquist.
pub struct WaveTables {
    tables: Vec<Vec<f32>>,
    /// Band-limited mips for waveforms 33..=35: `[w - 33][level][sample]`.
    /// Level `i` carries `MIP_HARMONICS[i + 1]` harmonics; the 32-harmonic
    /// top level is the full-resolution table in `tables` (kept bit-identical
    /// to the pre-mip engine).
    mips: Vec<Vec<Vec<f32>>>,
    pub size: usize,
}

const WAVE_SIZE: usize = 1024;

/// Harmonic counts of the band-limited mip levels, one per octave down: a
/// level carrying `h` harmonics stays alias-free while the played frequency
/// is at or below Nyquist / `h`. Level 0 (the full 32-harmonic table) lives
/// in `tables`; levels 1..=5 are built by [`WaveTables::new`].
const MIP_HARMONICS: [u32; 6] = [32, 16, 8, 4, 2, 1];

/// Lanczos-windowed harmonic list for a digital timbre (33 saw, 34 square,
/// 35 pulse 25%) truncated to `top` harmonics — the mip-level generator.
/// The window sigma is `top + 1`, matching the full-resolution tables'
/// window, so the harmonic taper has the same shape at every mip.
fn digital_harmonics(w: u8, top: u32) -> Vec<(u32, f32)> {
    let denom = top as f32 + 1.0;
    match w {
        // Square: odd harmonics only, at (1/k)·sinc(k/(top+1)).
        34 => (1..=top)
            .step_by(2)
            .map(|k| {
                let x = std::f32::consts::PI * k as f32 / denom;
                (k, x.sin() / x / k as f32)
            })
            .collect(),
        // Pulse, 25% duty: cosine series with the ideal pulse-train
        // envelope sin(π·k·d)/k, windowed the same way.
        35 => {
            let duty = 0.25f32;
            (1..=top)
                .map(|k| {
                    let kf = k as f32;
                    let win_x = std::f32::consts::PI * kf / denom;
                    let win = win_x.sin() / win_x;
                    (k, (std::f32::consts::PI * kf * duty).sin() / kf * win)
                })
                .collect()
        }
        // Saw (and the fallback): all harmonics at (1/k)·sinc(k/(top+1)).
        _ => (1..=top)
            .map(|k| {
                let x = std::f32::consts::PI * k as f32 / denom;
                (k, x.sin() / x / k as f32)
            })
            .collect(),
    }
}

impl WaveTables {
    pub fn new() -> Self {
        let mut tables = Vec::with_capacity(36);
        for w in 0..=35u8 {
            tables.push(build_waveform(w));
        }
        // One mip table per octave-down level (16/8/4/2/1 harmonics) for
        // each digital timbre, Lanczos-windowed and peak-normalized like
        // the full-resolution tables.
        let mips: Vec<Vec<Vec<f32>>> = (33..=35u8)
            .map(|w| {
                MIP_HARMONICS[1..]
                    .iter()
                    .map(|&top| {
                        let harmonics = digital_harmonics(w, top);
                        let mut table = vec![0.0f32; WAVE_SIZE];
                        if w == 35 {
                            synthesize_harmonics_cos(&mut table, &harmonics);
                        } else {
                            synthesize_harmonics(&mut table, &harmonics);
                        }
                        normalize_peak(&mut table);
                        table
                    })
                    .collect()
            })
            .collect();
        Self { tables, mips, size: WAVE_SIZE }
    }

    /// Linear-interpolated lookup over one waveform table (`size` entries,
    /// phase in cycles). Truncation arithmetic instead of `fract`/`floor`:
    /// those are libm calls in debug builds and this runs per sample per
    /// operator. The float-to-int cast truncates toward zero in two
    /// instructions.
    #[inline]
    fn sample_table(&self, table: &[f32], phase: f32) -> f32 {
        let mut p = phase - (phase as i32) as f32;
        if p < 0.0 {
            p += 1.0;
        }
        if p >= 1.0 {
            // f32 rounding can push p (e.g. -1e-9 + 1.0) to exactly 1.0.
            p -= 1.0;
        }
        let idx = p * self.size as f32;
        // p is in [0, 1) so idx is in [0, size); clamp guards the rounding
        // edge where idx can land exactly on size.
        let i0 = (idx as u32 as usize).min(self.size - 1);
        let i1 = if i0 + 1 < self.size { i0 + 1 } else { 0 };
        let frac = idx - (idx as u32) as f32;
        table[i0] * (1.0 - frac) + table[i1] * frac
    }

    /// Sample waveform `w` (0..=35) at phase `phase` (cycles).
    #[inline]
    pub fn sample(&self, w: u8, phase: f32) -> f32 {
        let w = w.min(35) as usize;
        self.sample_table(&self.tables[w], phase)
    }

    /// Band-limited sample: waveforms 33..=35 select the octave mip level
    /// whose harmonic content stays below Nyquist for `phase_inc` cycles
    /// per sample (`phase_inc = freq / sample_rate`), so upper octaves
    /// never alias past Nyquist. Waveforms 0..=32 delegate to [`sample`]
    /// unchanged.
    #[inline]
    pub fn sample_bandlimited(&self, w: u8, phase: f32, phase_inc: f32) -> f32 {
        if (33..=35).contains(&w) {
            // Nyquist harmonic budget: the top harmonic h must satisfy
            // h·freq <= sr/2, i.e. h <= 1 / (2·phase_inc). The 32-harmonic
            // full table fits whenever the budget allows it (bit-identical
            // to the pre-mip engine); otherwise take the smallest stored
            // level (16/8/4/2/1) that fits. Above Nyquist/2 nothing fits
            // and the 1-harmonic level is the least-bad choice.
            let limit = 1.0 / (2.0 * phase_inc.max(1e-7));
            if limit >= MIP_HARMONICS[0] as f32 {
                return self.sample(w, phase);
            }
            let mut level = MIP_HARMONICS.len() - 2;
            for (li, &h) in MIP_HARMONICS[1..].iter().enumerate() {
                if limit >= h as f32 {
                    level = li;
                    break;
                }
            }
            return self.sample_table(&self.mips[(w - 33) as usize][level], phase);
        }
        self.sample(w, phase)
    }
}

impl Default for WaveTables {
    fn default() -> Self {
        Self::new()
    }
}

fn build_waveform(w: u8) -> Vec<f32> {
    let mut table = vec![0.0f32; WAVE_SIZE];
    if w == 0 {
        return table; // blank waveform
    }
    // Sharp digital timbres (33..=35), peak-normalized so FM levels match
    // the sine operator. Saw/square harmonic amplitudes are Lanczos-windowed
    // (sigma = sinc(k/N) per harmonic), so the top harmonics taper toward
    // zero instead of folding back as hard aliasing above Nyquist on high
    // notes — the same trick band-limited wavetables use. Below ~F#5 the
    // harmonic limits stay under Nyquist anyway.
    match w {
        33 => {
            // Saw: harmonics 1..=32 at (1/k)·sinc(k/33).
            let harmonics: Vec<(u32, f32)> = (1..=32)
                .map(|k| {
                    let x = std::f32::consts::PI * k as f32 / 33.0;
                    (k, x.sin() / x / k as f32)
                })
                .collect();
            synthesize_harmonics(&mut table, &harmonics);
            normalize_peak(&mut table);
            return table;
        }
        34 => {
            // Square: odd harmonics 1..=31 at (1/k)·sinc(k/32).
            let harmonics: Vec<(u32, f32)> = (1..=31)
                .step_by(2)
                .map(|k| {
                    let x = std::f32::consts::PI * k as f32 / 32.0;
                    (k, x.sin() / x / k as f32)
                })
                .collect();
            synthesize_harmonics(&mut table, &harmonics);
            normalize_peak(&mut table);
            return table;
        }
        35 => {
            // Pulse, 25% duty: additive Lanczos-windowed cosine series.
            // A cosine-only sum is even about phase 0, so the reconstructed
            // pulse centres on the cycle boundary (high from -d/2 to +d/2)
            // and is DC-free by construction (no a0 term). Amplitudes
            // follow the ideal pulse-train Fourier coefficients
            // sin(π·k·d)/k (constant factor folded away by normalize_peak),
            // windowed by sinc(k/33) so the top harmonics taper toward zero
            // instead of folding back as aliasing above Nyquist.
            let duty = 0.25f32;
            let harmonics: Vec<(u32, f32)> = (1..=32)
                .map(|k| {
                    let kf = k as f32;
                    let win_x = std::f32::consts::PI * kf / 33.0;
                    let win = win_x.sin() / win_x;
                    (k, (std::f32::consts::PI * kf * duty).sin() / kf * win)
                })
                .collect();
            synthesize_harmonics_cos(&mut table, &harmonics);
            normalize_peak(&mut table);
            return table;
        }
        _ => {}
    }
    // Deterministic harmonic series per waveform index (2..=32).
    let mut harmonics: Vec<(u32, f32)> = vec![(1, 1.0)];
    if w % 3 == 1 && w > 1 {
        harmonics.push((2, 0.25));
    } else if w % 3 == 2 && w > 1 {
        harmonics.push((2, 0.125));
    }
    if w % 5 == 2 && w > 1 {
        harmonics.push((3, 0.125));
    }
    if w % 7 == 3 && w > 1 {
        harmonics.push((4, 0.0625));
    }
    if w % 4 == 1 && w > 8 {
        harmonics.push((5, 0.0625));
    }
    let peak: f32 = harmonics.iter().map(|(_, a)| a).sum();
    for (i, slot) in table.iter_mut().enumerate() {
        let x = 2.0 * std::f32::consts::PI * (i as f32 / WAVE_SIZE as f32);
        let mut v = 0.0;
        for &(h, a) in &harmonics {
            v += a * (h as f32 * x).sin();
        }
        *slot = v / peak;
    }
    table
}

/// Sum harmonics `a * sin(h * 2πx)` into the table (no normalization).
fn synthesize_harmonics(table: &mut [f32], harmonics: &[(u32, f32)]) {
    for (i, slot) in table.iter_mut().enumerate() {
        let x = 2.0 * std::f32::consts::PI * (i as f32 / WAVE_SIZE as f32);
        let mut v = 0.0;
        for &(h, a) in harmonics {
            v += a * (h as f32 * x).sin();
        }
        *slot = v;
    }
}

/// Sum harmonics `a * cos(h * 2πx)` into the table (no normalization).
/// The cosine basis yields an even, DC-free table — used for the pulse,
/// whose ideal spectrum centres the duty cycle on phase 0.
fn synthesize_harmonics_cos(table: &mut [f32], harmonics: &[(u32, f32)]) {
    for (i, slot) in table.iter_mut().enumerate() {
        let x = 2.0 * std::f32::consts::PI * (i as f32 / WAVE_SIZE as f32);
        let mut v = 0.0;
        for &(h, a) in harmonics {
            v += a * (h as f32 * x).cos();
        }
        *slot = v;
    }
}

/// Scale the table so its loudest sample is exactly 1.0 (matches the sine
/// operator's peak, keeping FM modulation depths comparable).
fn normalize_peak(table: &mut [f32]) {
    let peak = table.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    if peak > 0.0 {
        for v in table.iter_mut() {
            *v /= peak;
        }
    }
}

/// LFO waveform sample, `phase` in cycles.
///
/// Waves: 0 triangle, 1 saw down, 2 saw up, 3 square, 4 sine, 5 sample & hold.
pub fn lfo_sample(wave: u8, phase: f32) -> f32 {
    let p = phase.fract();
    match wave.min(5) {
        0 => {
            // triangle in [-1, 1]
            if p < 0.5 {
                4.0 * p - 1.0
            } else {
                3.0 - 4.0 * p
            }
        }
        1 => 1.0 - 2.0 * p,      // saw down
        2 => 2.0 * p - 1.0,      // saw up
        3 => {
            if p < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        4 => (p * 2.0 * std::f32::consts::PI).sin(), // sine
        _ => {
            // sample & hold: deterministic pseudo-random value per cycle.
            // NOTE: this pure form only works for phase >= 1.0 inputs; the
            // engine drives wave 5 through [`LfoState::process`], which
            // latches a stateful value on every phase wrap (the phase is
            // kept in [0, 1), so this branch would otherwise be constant).
            let cycle = phase.floor() as i64;
            let h = (cycle.wrapping_mul(1103515245).wrapping_add(12345) >> 16) & 0xFFF;
            (h as f32) / 2047.5 - 1.0
        }
    }
}

/// Per-voice LFO state.
///
/// Wave 5 (sample & hold) is stateful: the phase wraps into [0, 1), so a
/// pure function of the phase can never see cycle boundaries. The held value
/// and its generator state therefore live here and refresh on every wrap.
#[derive(Clone, Debug)]
pub struct LfoState {
    pub phase: f32,
    pub time: f32,
    /// Sample & hold value (wave 5), refreshed on every LFO cycle wrap.
    sh_value: f32,
    /// LCG state for the sample & hold generator.
    rng: u32,
}

impl Default for LfoState {
    fn default() -> Self {
        Self {
            phase: 0.0,
            time: 0.0,
            sh_value: 0.0,
            rng: 0x1234_5678,
        }
    }
}

impl LfoState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance the LFO by `dt` seconds; returns the current waveform value in
    /// [-1, 1] (0 before the delay elapses).
    pub fn process(&mut self, dt: f32, speed: u8, delay: u8, wave: u8) -> f32 {
        self.phase += lfo_speed_to_hz(speed) * dt;
        if self.phase >= 1.0 {
            // Keep phase bounded: unbounded f32 accumulation loses precision.
            self.phase %= 1.0;
            // Sample & hold: latch a new pseudo-random value per cycle.
            // (Max LFO rate is ~10 Hz and blocks are <= 64 samples, so one
            // wrap per call is the worst case; `%=` keeps the phase in range.)
            self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
            self.sh_value = (self.rng >> 8) as f32 / 8_388_607.5 - 1.0;
        }
        self.time += dt;
        if self.time < lfo_delay_to_sec(delay) {
            return 0.0;
        }
        if wave.min(5) == 5 {
            self.sh_value
        } else {
            lfo_sample(wave, self.phase)
        }
    }
}

/// Compute the oscillator frequency in Hz for a note + operator patch.
pub fn operator_hz(note: u8, op: &OperatorPatch, bend_semitones: f32) -> f32 {
    let note_hz = Patch::note_hz(note);
    let ratio = Patch::op_multiplier(op)
        * 2.0f32.powf(Patch::detune_cents(op.detune, note_hz) / 1200.0);
    let cents = bend_semitones * 100.0;
    note_hz * ratio * 2.0f32.powf(cents / 1200.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_gain_zero_level_is_silent() {
        // 0 level: gain 2^(0 - 14), the envelope floor.
        let g = level_gain(0);
        assert!(g < 0.001, "level 0 gain {g}");
        // Full target (2944<<16, the dexed full-scale target): half-amp-ish.
        let full = level_gain(2944 << 16);
        assert!((full - 0.1768).abs() < 0.005, "full gain {full}");
    }

    #[test]
    fn rate_is_monotonic_and_bounded() {
        assert!(rate_to_units_per_sec(99) > rate_to_units_per_sec(50));
        assert!(rate_to_units_per_sec(50) > rate_to_units_per_sec(0));
        // floor: full 99-unit range in at most ~40 s at rate 0
        assert!(99.0 / rate_to_units_per_sec(0) <= 40.0 + 1e-3);
        // rate 99 is very fast: full range in well under 10 ms
        assert!(99.0 / rate_to_units_per_sec(99) < 0.01);
    }

    #[test]
    fn scale_velocity_matches_reference() {
        // Locked against the dexed reference formula (graph.py):
        // vel 127, depth 7: scaled = ((7 * 15 + 7) >> 3) << 4 = 224 microsteps
        assert_eq!(scale_velocity(127, 7), 224);
        // vel 1, depth 7: scaled = ((7 * -239 + 7) >> 3) << 4 = -3344
        assert_eq!(scale_velocity(1, 7), -3344);
        // depth 0: no effect
        assert_eq!(scale_velocity(127, 0), ((0 * 15 + 7) >> 3) << 4);
    }

    #[test]
    fn scale_outlevel_matches_reference() {
        // 0..=19 use the levellut; 20+ adds 28 (dexed env.cc).
        assert_eq!(scale_outlevel(0), 0);
        assert_eq!(scale_outlevel(2), 9);
        assert_eq!(scale_outlevel(19), 46);
        assert_eq!(scale_outlevel(20), 48);
        assert_eq!(scale_outlevel(99), 127);
    }

    #[test]
    fn scale_rate_matches_reference() {
        // dexed ScaleRate: x = min(31, max(0, note/3 - 7)); delta = (sens*x) >> 3.
        assert_eq!(scale_rate(60, 0), 0); // neutral depth: never scales
        assert_eq!(scale_rate(21, 7), 0); // bottom of the keyboard: x clamps to 0
        assert!(scale_rate(96, 7) > scale_rate(36, 7)); // higher note, faster
        assert_eq!(scale_rate(96, 7), (7 * 25) >> 3); // x = 96/3 - 7 = 25
        assert_eq!(scale_rate(127, 7), (7 * 31) >> 3); // x clamps at 31: max offset 27
    }

    #[test]
    fn scale_level_matches_dexed_goldens() {
        // Goldens computed directly from asb2m10/dexed source/msfa/dx7note.cc
        // ScaleLevel/ScaleCurve: offset = note - bp - 17; group = (offset+1)/3
        // (right) or -(offset-1)/3 (left); linear (curve 0/3) = (group*depth*329)>>12;
        // exp (curve 1/2) = (exp_scale_data[min(group,32)]*depth*329)>>15; curves
        // 0/1 negate. Curve encoding 0=-LIN, 1=-EXP, 2=+EXP, 3=+LIN.
        let cases: [(u8, u8, u8, u8, u8, u8, i32); 9] = [
            (36, 39, 99, 99, 0, 0, -55),  // left -LIN: roll off below breakpoint
            (108, 39, 0, 99, 0, 2, 38),   // right +EXP: boost above breakpoint
            (60, 39, 50, 99, 1, 3, 7),    // right +LIN
            (48, 60, 99, 50, 1, 0, -10),  // left -EXP
            (56, 39, 99, 99, 2, 2, 0),    // exactly at the hinge (bp + 17) -> 0
            (100, 39, 0, 0, 2, 2, 0),     // depth 0 -> 0
            (120, 39, 0, 99, 0, 3, 166),  // right +LIN, past 127 (caller clamps)
            (30, 60, 99, 0, 2, 0, 32),    // left +EXP: boost below breakpoint
            (24, 39, 99, 0, 0, 0, -87),   // left -LIN
        ];
        for &(note, bp, ld, rd, lc, rc, expected) in &cases {
            assert_eq!(
                scale_level(note, bp, ld, rd, lc, rc),
                expected,
                "scale_level({note}, bp {bp}, L {ld} c{lc}, R {rd} c{rc})"
            );
        }
    }

    #[test]
    fn scale_level_signs_and_hinge() {
        // -curves (0/1) attenuate away from the breakpoint, +curves (2/3) boost.
        assert!(scale_level(36, 39, 99, 99, 0, 0) < 0);
        assert!(scale_level(36, 39, 99, 99, 1, 1) < 0);
        assert!(scale_level(36, 39, 99, 99, 2, 2) > 0);
        assert!(scale_level(36, 39, 99, 99, 3, 3) > 0);
        // Neutral default (all depths 0): no offset at any note, any curve.
        for note in [21u8, 60, 96, 120] {
            assert_eq!(scale_level(note, 43, 0, 0, 3, 3), 0);
        }
        // Three-semitone dead zone centred on the hinge (bp 43 + 17 = C4).
        for note in [59u8, 60, 61] {
            assert_eq!(scale_level(note, 43, 99, 99, 3, 3), 0, "hinge note {note}");
        }
    }

    #[test]
    fn compute_outlevel_applies_kls_in_dexed_order() {
        // dexed order: scaleoutlevel + kls -> min(127) -> <<5 -> + velocity -> max(0).
        assert_eq!(compute_outlevel(99, 64, 0, 0), 127 << 5); // neutral: unchanged
        assert_eq!(compute_outlevel(99, 64, 0, -32), 95 << 5); // KLS attenuation
        assert_eq!(compute_outlevel(99, 64, 0, 500), 127 << 5); // boost clamps at 127
        assert_eq!(compute_outlevel(99, 64, 0, -1000), 0); // deep cut silences, no wrap
    }

    #[test]
    fn envelope_attack_decay_release() {
        let op = OperatorPatch {
            rate1: 90,
            rate2: 60,
            rate3: 30,
            rate4: 60,
            level1: 70,
            level2: 50,
            level3: 30,
            level4: 5,
            ..OperatorPatch::default()
        };
        let mut env = DexedEnvelope::new();
        let outlevel = compute_outlevel(99, 100, op.velocity, 0);
        env.init(
            [op.rate1, op.rate2, op.rate3, op.rate4],
            [op.level1, op.level2, op.level3, op.level4],
            outlevel,
            0,
            44100.0,
        );
        assert_eq!(env.ix, 0);
        assert!(env.level < (1716 << 16) + (1 << 20), "starts at the jump floor");
        // Attack ramps toward L1 (target ~2944-ish for this level).
        let mut guard = 0;
        while env.ix == 0 && guard < 1000 {
            env.getsample();
            guard += 1;
        }
        assert_eq!(env.ix, 1, "attack advances to decay");
        // Decay goes toward L2 / sustain.
        guard = 0;
        while env.ix == 1 && guard < 20000 {
            env.getsample();
            guard += 1;
        }
        assert_eq!(env.ix, 2, "decay advances to sustain");
        // Sustain slopes toward L3, then parks at ix 3 while the key is held
        // (the dexed behaviour: at ix 3 with key held, getsample is a no-op).
        guard = 0;
        while env.ix == 2 && guard < 50000 {
            env.getsample();
            guard += 1;
        }
        assert_eq!(env.ix, 3, "sustain slope finishes parked at ix 3");
        let parked_level = env.level;
        env.getsample();
        assert_eq!(env.ix, 3, "sustain parks at ix 3 (no advance while key held)");
        assert_eq!(env.level, parked_level);
        // Release: keyup → ix 3 already, falling toward L4; completes at ix 4.
        env.keydown(false);
        assert_eq!(env.ix, 3);
        guard = 0;
        while env.ix == 3 && guard < 200000 {
            env.getsample();
            guard += 1;
        }
        assert_eq!(env.ix, 4, "release reaches the release target");
    }

    #[test]
    fn envelope_attack_reaches_target_quickly() {
        // The dexed attack jump: full ramp completes in a handful of block
        // calls (not hundreds of samples).
        let mut env = DexedEnvelope::new();
        let outlevel = compute_outlevel(99, 100, 0, 0);
        env.init([72, 48, 32, 52], [71, 54, 37, 14], outlevel, 0, 44100.0);
        let mut calls = 0;
        while env.ix == 0 && calls < 50 {
            env.getsample();
            calls += 1;
        }
        assert!(calls <= 10, "attack too slow: {calls} blocks");
        assert_eq!(env.ix, 1);
    }

    #[test]
    fn envelope_update_keeps_segment() {
        // Live patch edits update targets without retriggering the attack.
        let mut env = DexedEnvelope::new();
        env.init([60, 45, 35, 45], [77, 61, 47, 29], compute_outlevel(99, 100, 7, 0), 0, 44100.0);
        for _ in 0..50 {
            env.getsample();
        }
        let ix_before = env.ix;
        env.update([60, 45, 35, 45], [77, 61, 47, 29], compute_outlevel(99, 100, 0, 0), 0, 44100.0);
        assert_eq!(env.ix, ix_before);
    }

    #[test]
    fn envelope_is_inactive_after_release_completes() {
        // L4 = 0 → release end recycles the envelope.
        let mut env = DexedEnvelope::new();
        env.init([90, 60, 40, 40], [70, 50, 30, 0], compute_outlevel(99, 100, 0, 0), 0, 44100.0);
        for _ in 0..200 {
            env.getsample();
        }
        env.keydown(false);
        let mut guard = 0;
        while env.is_active() && guard < 200000 {
            env.getsample();
            guard += 1;
        }
        assert!(!env.is_active(), "envelope should be inactive at release end");
    }

    #[test]
    fn waveform_blank_is_silent() {
        let wt = WaveTables::new();
        for i in 0..16 {
            assert_eq!(wt.sample(0, i as f32 / 16.0), 0.0);
        }
    }

    #[test]
    fn lfo_phase_stays_bounded() {
        let mut lfo = LfoState::new();
        // One minute at the fastest LFO speed: phase must wrap into [0, 1)
        // instead of accumulating without bound (f32 precision).
        for _ in 0..44100 * 60 {
            lfo.process(1.0 / 44100.0, 99, 0, 1);
        }
        assert!((0.0..1.0).contains(&lfo.phase), "phase escaped [0,1): {}", lfo.phase);
    }

    #[test]
    fn waveform_sine_shape() {
        let wt = WaveTables::new();
        let peak = wt.sample(1, 0.25);
        assert!(peak > 0.9 && peak <= 1.001);
        // Zero crossings at 0 and half-cycle; negative peak at 0.75.
        assert!(wt.sample(1, 0.5).abs() < 0.001);
        assert!(wt.sample(1, 0.75) < -0.9);
        // waveform 1 is a pure sine (no harmonic content):
        assert!((wt.sample(1, 1.0 / 3.0) - (2.0 * std::f32::consts::PI / 3.0).sin()).abs() < 0.01);
    }

    #[test]
    fn saw_table_shape() {
        let wt = WaveTables::new();
        // Odd about the cycle start: s(1 - p) = -s(p) (exact for a sum of
        // sine harmonics on the uniform grid).
        for i in 0..1024 {
            let p = i as f32 / 1024.0;
            let a = wt.sample(33, p);
            let b = wt.sample(33, 1.0 - p);
            let neg = -b;
            assert!((a + b).abs() < 1e-4, "saw not odd-symmetric at {p}: {a} vs {neg}");
        }
        // Peak-normalized like the sine operator.
        let peak = (0..1024)
            .map(|i| wt.sample(33, i as f32 / 1024.0).abs())
            .fold(0.0f32, |m, v| m.max(v));
        assert!((peak - 1.0).abs() < 1e-3, "saw peak {peak}");
        // Richer than every 5-harmonic extension (2..=32).
        for w in 2..=32u8 {
            let differs = (0..128).any(|i| {
                let p = i as f32 / 128.0;
                (wt.sample(33, p) - wt.sample(w, p)).abs() > 1e-3
            });
            assert!(differs, "saw indistinguishable from extension {w}");
        }
    }

    #[test]
    fn square_table_shape() {
        let wt = WaveTables::new();
        // Flat tops: positive through the first half, negative through the
        // second (Gibbs-normalized values sit near ±0.9 at the centres).
        assert!(wt.sample(34, 0.25) > 0.75, "square top: {}", wt.sample(34, 0.25));
        assert!(wt.sample(34, 0.75) < -0.75, "square bottom: {}", wt.sample(34, 0.75));
        // Half-wave symmetry (odd harmonics only): s(p + 0.5) = -s(p).
        for i in 0..512 {
            let p = i as f32 / 1024.0;
            let a = wt.sample(34, p);
            let b = wt.sample(34, p + 0.5);
            assert!((a + b).abs() < 1e-4, "square not half-wave symmetric at {p}");
        }
        // No even-harmonic content: projection onto sin(2x) is zero.
        let mut c2 = 0.0;
        for i in 0..1024 {
            let p = i as f32 / 1024.0;
            c2 += wt.sample(34, p) * (2.0 * 2.0 * std::f32::consts::PI * p).sin();
        }
        assert!(c2.abs() < 0.05, "square has even-harmonic content: {c2}");
        // Distinct from the saw.
        let differs = (0..128).any(|i| {
            let p = i as f32 / 128.0;
            (wt.sample(34, p) - wt.sample(33, p)).abs() > 1e-3
        });
        assert!(differs, "square identical to saw");
    }

    #[test]
    fn pulse_table_shape() {
        let wt = WaveTables::new();
        // 25% duty centred on phase 0 (cosine series): the peak sits at the
        // cycle boundary, not at a quarter-cycle like a comparator pulse.
        let centre = wt.sample(35, 0.0);
        assert!(centre > 0.85, "pulse centre not near peak: {centre}");
        // Peak-normalized like the other digital timbres.
        let peak = (0..1024)
            .map(|i| wt.sample(35, i as f32 / 1024.0).abs())
            .fold(0.0f32, |m, v| m.max(v));
        assert!((peak - 1.0).abs() < 1e-3, "pulse peak {peak}");
        // DC-free: cosine-only series, cycle mean is zero by construction.
        let mut mean = 0.0;
        let mut high = 0usize;
        for i in 0..1024 {
            let v = wt.sample(35, i as f32 / 1024.0);
            mean += v;
            if v > 0.0 {
                high += 1;
            }
        }
        assert!(mean.abs() < 0.01, "pulse has DC offset: {mean}");
        // ~25% duty: a quarter of the cycle is positive (edges smear by a
        // couple of percent under the band limit, hence the loose window).
        let duty = high as f32 / 1024.0;
        assert!(duty > 0.18 && duty < 0.32, "pulse duty {duty} outside 25% window");
        // Even symmetry about the cycle: s(p) = s(1 - p).
        for i in 0..1024 {
            let p = i as f32 / 1024.0;
            let a = wt.sample(35, p);
            let b = wt.sample(35, 1.0 - p);
            assert!((a - b).abs() < 1e-4, "pulse not even-symmetric at {p}: {a} vs {b}");
        }
        // Distinct from the saw and the square.
        let differs_saw = (0..128).any(|i| {
            let p = i as f32 / 128.0;
            (wt.sample(35, p) - wt.sample(33, p)).abs() > 1e-3
        });
        assert!(differs_saw, "pulse identical to saw");
        let differs_square = (0..128).any(|i| {
            let p = i as f32 / 128.0;
            (wt.sample(35, p) - wt.sample(34, p)).abs() > 1e-3
        });
        assert!(differs_square, "pulse identical to square");
    }

    #[test]
    fn lfo_waveforms_in_range() {
        for wave in 0..=5u8 {
            for i in 0..64 {
                let v = lfo_sample(wave, i as f32 / 64.0);
                assert!(v >= -1.001 && v <= 1.001, "wave {wave} sample {i} = {v}");
            }
        }
    }

    #[test]
    fn lfo_sample_and_hold_steps_per_cycle() {
        // Wave 5 must latch a NEW pseudo-random value on every cycle wrap,
        // not sit at a constant DC value (the phase is kept in [0, 1), so a
        // pure function of the phase can never advance on its own).
        let mut lfo = LfoState::new();
        let dt = 1.0 / 44100.0;
        let mut per_cycle: Vec<f32> = Vec::new();
        for _ in 0..44100 * 6 {
            let before = lfo.phase;
            let v = lfo.process(dt, 99, 0, 5);
            assert!((-1.0..=1.0).contains(&v), "S&H out of range: {v}");
            if lfo.phase < before {
                per_cycle.push(v); // one value per completed cycle
            }
        }
        assert!(per_cycle.len() >= 20, "expected >= 20 cycles, got {}", per_cycle.len());
        let distinct = {
            let mut s: Vec<f32> = per_cycle.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            s.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            s.len()
        };
        assert!(distinct >= 8, "S&H stuck at DC: only {distinct} distinct values");
    }

    #[test]
    fn attack_jump_never_overshoots_target() {
        // Quiet operator: the segment-0 target sits BELOW the 1716<<16
        // attack floor. The jump must clamp to the target within the same
        // call — never emit a level above it (no transient spike).
        let mut env = DexedEnvelope::new();
        // level1 = 5 (very quiet) → target < 1716<<16.
        env.init([20, 30, 40, 50], [5, 5, 5, 50], 4064, 0, 44100.0);
        let seg0_target = env.targetlevel;
        assert!(seg0_target < 1716 << 16, "test premise: quiet target above the floor");
        let v = env.getsample();
        assert!(v <= seg0_target, "attack jump overshot: {v} > {seg0_target}");
        assert_eq!(v, seg0_target);
        assert_eq!(env.ix, 1, "segment 0 completes in one block");

        // Loud operator: the jump lifts to the floor, then the exponential
        // curve ramps toward the (higher) target — never above it.
        let mut env2 = DexedEnvelope::new();
        env2.init([20, 30, 40, 50], [89, 60, 40, 50], 4064, 0, 44100.0);
        let loud_target = env2.targetlevel;
        assert!(loud_target > 1716 << 16, "test premise: loud target above the floor");
        for _ in 0..4096 {
            let v = env2.getsample();
            assert!(v <= loud_target, "attack overshot target: {v} > {loud_target}");
            if env2.ix >= 1 {
                break;
            }
        }
    }

    #[test]
    fn lfo_respects_delay() {
        let mut lfo = LfoState::new();
        let dt = 1.0 / 44100.0;
        for _ in 0..4410 {
            assert_eq!(lfo.process(dt, 50, 99, 4), 0.0);
        }
        let mut nonzero = false;
        for _ in 0..44100 {
            if lfo.process(dt, 50, 0, 4) != 0.0 {
                nonzero = true;
                break;
            }
        }
        assert!(nonzero);
    }

    #[test]
    fn operator_hz_octave_and_bend() {
        let op = OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 0, ..OperatorPatch::default() };
        assert!((operator_hz(69, &op, 0.0) - 440.0).abs() < 0.01);
        assert!((operator_hz(81, &op, 0.0) - 880.0).abs() < 0.01);
        assert!((operator_hz(69, &op, 12.0) - 880.0).abs() < 0.01);
        // ratio 2 operator an octave up
        let op2 = OperatorPatch { freq_coarse: 2, ..OperatorPatch::default() };
        assert!((operator_hz(69, &op2, 0.0) - 880.0).abs() < 0.01);
        // Detune at A4: one unit ≈ +0.97 cents (pitch-dependent, DX7-like).
        let opd = OperatorPatch { freq_coarse: 1, freq_fine: 0, detune: 1, ..OperatorPatch::default() };
        assert!((operator_hz(69, &opd, 0.0) - 440.25).abs() < 0.1);
    }

    #[test]
    fn bandlimited_saw_at_c7_stays_below_nyquist() {
        // C7 saw at 44.1 kHz: the full 32-harmonic table puts harmonics
        // 11..32 above Nyquist (22.05 kHz), where they fold back as
        // inharmonic components — harmonic 11 at 23.0 kHz aliases to
        // 21.1 kHz, harmonic 12 at 25.1 kHz to 19.0 kHz, and so on.
        // sample_bandlimited picks the 8-harmonic mip for this phase
        // increment (budget 1/(2·inc) ≈ 10.5 harmonics), whose top harmonic
        // (8·f0 ≈ 16.7 kHz) sits under Nyquist, so the band above the mip
        // cutoff stays clean.
        let wt = WaveTables::new();
        let sr = 44100.0f32;
        let f0 = Patch::note_hz(96); // C7 ≈ 2093 Hz
        let inc = f0 / sr;
        let n = 4096;
        let mut sig_bl = vec![0.0f32; n];
        let mut sig_full = vec![0.0f32; n];
        let mut phase = 0.0f32;
        for i in 0..n {
            sig_bl[i] = wt.sample_bandlimited(33, phase, inc);
            sig_full[i] = wt.sample(33, phase);
            phase += inc;
            if phase >= 1.0 {
                phase -= 1.0;
            }
        }
        // Hann-window both renders before measuring: the rectangular
        // window's 1/f skirt from the fundamental alone contributes ~2.5%
        // across this band (194.5 non-coherent cycles in the window) and
        // swamps the mip's near-zero leak — the raw comparison would
        // measure windowing, not aliasing.
        let win: Vec<f32> = (0..n)
            .map(|i| {
                0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos())
            })
            .collect();
        let w_bl: Vec<f32> = sig_bl.iter().zip(&win).map(|(s, w)| s * w).collect();
        let w_full: Vec<f32> = sig_full.iter().zip(&win).map(|(s, w)| s * w).collect();

        // Goertzel amplitude at frequency f (≈ the tone's amplitude for a
        // pure resonant tone over a long window). Standard recursion
        // s[n] = x[n] + c·s[n-1] - s[n-2] with c = 2·cos(w): the
        // characteristic roots sit on the unit circle, so the state stays
        // bounded. (The sign-flipped variant has real roots off the unit
        // circle and explodes to ±inf — that overflow once showed up here.)
        let amp = |sig: &[f32], f: f32| {
            let w = 2.0 * std::f32::consts::PI * f / sr;
            let c = 2.0 * w.cos();
            let (mut s1, mut s2) = (0.0f32, 0.0f32);
            for &x in sig {
                let s = x + c * s1 - s2;
                s2 = s1;
                s1 = s;
            }
            ((s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0)).sqrt() * 2.0 / sig.len() as f32
        };
        // Hann's coherent gain is 0.5: double the result to read true
        // amplitudes (consistent for fundamental and band sums alike).
        let fund_bl = amp(&w_bl, f0) * 2.0;
        let fund_full = amp(&w_full, f0) * 2.0;
        assert!(fund_bl > 0.25 && fund_full > 0.25, "fundamental missing: {} / {}", fund_bl, fund_full);
        // Total amplitude in the band above the mip cutoff (harmonic 10 ≈
        // 20.9 kHz up to Nyquist): the band-limited render has nothing
        // there; the single-table lookup carries the real harmonic 10 plus
        // the aliased harmonic 11 folding into 21.1 kHz.
        let band = |sig: &[f32]| -> f32 {
            let mut e = 0.0f32;
            let mut f = 10.0 * f0;
            while f < sr / 2.0 {
                e += amp(sig, f);
                f += 10.0;
            }
            e
        };
        let bl_high = band(&w_bl) * 2.0;
        let full_high = band(&w_full) * 2.0;
        assert!(
            bl_high < 0.02 * fund_bl,
            "band-limited C7 saw leaks above the mip cutoff: {bl_high} vs fundamental {fund_bl}"
        );
        assert!(
            full_high > 3.0 * bl_high,
            "single-table C7 saw should leak far more: {full_high} vs {bl_high}"
        );
        assert!(
            full_high > 0.05 * fund_full,
            "single-table leak too small to be meaningful: {full_high}"
        );
    }
}
