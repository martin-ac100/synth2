//! Zero-allocation room reverb: a 4-channel feedback delay network (FDN)
//! mixed by a unitary Hadamard matrix.
//!
//! The network is four mutually prime delay lines (prime lengths keep the
//! echoes from marching in lockstep) whose read values are lowpass-damped
//! (HF absorption per pass, so the tail darkens as it decays), mixed by the
//! 4x4 Hadamard matrix — energy-preserving, so stability rests entirely on
//! the feedback coefficient — and re-injected with a stereo input pair
//! (L into lines 0/2, R into lines 1/3 with the right side inverted for a
//! decorrelated image). The wet output taps lines 0+2 left and 1+3 right.
//!
//! Everything is fixed-size: four `[f32; MAX_DELAY]` buffers, four write
//! positions and four damping states. After [`FdnReverb::new`] the per-
//! sample [`FdnReverb::process`] performs zero heap allocations, so it is
//! safe to call from the audio thread. `mix == 0` bypasses the network
//! bit-exactly (the dry pair is returned untouched and no state is read or
//! written), which keeps dry renders — and the golden checksums — identical.

/// Maximum delay-line length in samples. The base lengths scale with the
/// sample rate (`sample_rate / 44100`), so this leaves headroom up to
/// ~96 kHz, where the shortest line (1499 · 2.18 ≈ 3263) still fits; longer
/// lines clamp to `MAX_DELAY - 1` instead of overflowing the buffers.
pub const MAX_DELAY: usize = 4096;

/// Mutually prime base delay lengths in samples at 44.1 kHz. Being
/// mutually prime (and incommensurate after scaling), the four lines never
/// re-align into a metallic ringing pattern.
pub const BASE_DELAYS: [usize; 4] = [1499, 1997, 2503, 3001];

/// A 4-channel Hadamard-mixed feedback delay network.
pub struct FdnReverb {
    /// The four delay lines (fixed-size: no heap after `new`).
    bufs: [[f32; MAX_DELAY]; 4],
    /// Write position per line.
    pos: [usize; 4],
    /// 1-pole lowpass state per line (HF damping of the recirculation).
    lp: [f32; 4],
}

impl FdnReverb {
    /// A cleared network: silent lines, positions at zero, no damping state.
    pub fn new() -> Self {
        Self {
            bufs: [[0.0; MAX_DELAY]; 4],
            pos: [0; 4],
            lp: [0.0; 4],
        }
    }

    /// Silence the network (lines, positions and damping state).
    pub fn clear(&mut self) {
        for b in self.bufs.iter_mut() {
            for s in b.iter_mut() {
                *s = 0.0;
            }
        }
        self.pos = [0; 4];
        self.lp = [0.0; 4];
    }

    /// True when nothing has ever been written: all buffers, positions and
    /// damping states are zero. Used to assert the mix-0 bypass leaves the
    /// network untouched.
    pub fn is_clear(&self) -> bool {
        self.pos.iter().all(|&p| p == 0)
            && self.lp.iter().all(|&v| v == 0.0)
            && self.bufs.iter().all(|b| b.iter().all(|&v| v == 0.0))
    }

    /// Process one stereo sample pair and return the (dry + wet) pair.
    ///
    /// `mix` 0..=99 selects the wet amount (0 = exact bypass: the inputs
    /// are returned unchanged and no state is touched); `decay` 0..=99
    /// sets the per-loop feedback (0.35..=0.92 — strictly below unity, so
    /// the network is unconditionally stable at any setting); `damp` 0..=99
    /// sets the 1-pole HF absorption per pass. Delay lengths scale with
    /// `sample_rate` and clamp into the fixed buffers.
    #[inline]
    pub fn process(
        &mut self,
        l: f32,
        r: f32,
        mix: u8,
        decay: u8,
        damp: u8,
        sample_rate: f32,
    ) -> (f32, f32) {
        if mix == 0 {
            // Exact bypass: dry out, no state read or written.
            return (l, r);
        }
        // Feedback per loop pass: 0.35 at decay 0 up to 0.92 at decay 99 —
        // strictly < 1.0, so with the unitary mixer below the network can
        // never blow up.
        let fb = 0.35 + 0.57 * (decay.min(99) as f32 / 99.0);
        // 1-pole lowpass coefficient: 0.05 (little absorption) up to 0.80
        // (heavy damping) at damp 99.
        let lp_a = 0.05 + 0.75 * (damp.min(99) as f32 / 99.0);
        // Delay lengths scale with the sample rate; the clamp keeps every
        // line inside the fixed buffers for any sane rate.
        let scale = sample_rate / 44100.0;

        // Raw reads from the four lines.
        let mut raw = [0.0f32; 4];
        for i in 0..4 {
            raw[i] = self.bufs[i][self.pos[i]];
        }
        // 1-pole HF damping inside each loop: the recirculating signal is
        // the lowpass of the raw read, so every pass absorbs highs and the
        // tail darkens as it decays. The filtered value `d` feeds the
        // Hadamard mixer and the wet taps.
        let mut d = [0.0f32; 4];
        for i in 0..4 {
            self.lp[i] = raw[i] * (1.0 - lp_a) + self.lp[i] * lp_a;
            d[i] = self.lp[i];
        }
        // Unitary 4x4 Hadamard mix: ||mixed|| == ||d|| (energy-preserving),
        // so stability rests entirely on fb < 1.
        let a = d[0] + d[1];
        let b = d[0] - d[1];
        let c = d[2] + d[3];
        let e = d[2] - d[3];
        let mixed = [0.5 * (a + c), 0.5 * (b + e), 0.5 * (a - c), 0.5 * (b - e)];
        // Stereo injection: L into lines 0/2, R into lines 1/3 (inverted for
        // a decorrelated image); write back with feedback.
        let inj = [0.5 * l, 0.5 * r, 0.5 * l, -0.5 * r];
        for i in 0..4 {
            self.bufs[i][self.pos[i]] = mixed[i] * fb + inj[i];
            let len = ((BASE_DELAYS[i] as f32 * scale) as usize).clamp(64, MAX_DELAY - 1);
            self.pos[i] += 1;
            if self.pos[i] >= len {
                self.pos[i] = 0;
            }
        }
        // Stereo wet taps: lines 0+2 left, 1+3 right.
        let wet_l = 0.5 * (d[0] + d[2]);
        let wet_r = 0.5 * (d[1] + d[3]);
        let w = mix.min(99) as f32 / 99.0;
        // Constant-ish power dry dip: the dry path loses up to 35% at full
        // wet so the mix does not jump in loudness as `mix` rises.
        let dry_gain = 1.0 - 0.35 * w;
        (l * dry_gain + wet_l * w, r * dry_gain + wet_r * w)
    }
}

impl Default for FdnReverb {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_is_bit_exact_and_touches_no_state() {
        let mut rv = FdnReverb::new();
        // Exact dry passthrough at mix 0, for any other parameter values.
        let (l, r) = rv.process(0.7, -0.3, 0, 99, 99, 44100.0);
        assert_eq!((l, r), (0.7, -0.3));
        for _ in 0..256 {
            let (l, r) = rv.process(0.25, -0.5, 0, 99, 0, 48000.0);
            assert_eq!((l, r), (0.25, -0.5));
        }
        // Nothing was written: buffers, positions and damping state untouched.
        assert!(rv.is_clear());
    }

    #[test]
    fn max_decay_tail_decays_and_stays_finite() {
        let mut rv = FdnReverb::new();
        let secs = 44100usize * 2;
        let mut outs = vec![0.0f32; secs * 2];
        for i in 0..secs {
            // One impulse, then silence: the network must ring down on its
            // own at the worst-case feedback (decay 99 -> fb 0.92).
            let (l, r) = if i == 0 {
                rv.process(1.0, -1.0, 99, 99, 45, 44100.0)
            } else {
                rv.process(0.0, 0.0, 99, 99, 45, 44100.0)
            };
            outs[i * 2] = l;
            outs[i * 2 + 1] = r;
        }
        assert!(outs.iter().all(|s| s.is_finite()), "reverb produced NaN/Inf");
        let energy = |from: usize| -> f64 {
            outs[from..from + 44100 * 2]
                .iter()
                .map(|s| (*s as f64) * (*s as f64))
                .sum()
        };
        let early = energy(0);
        let late = energy(secs * 2 - 44100 * 2);
        assert!(early > 0.0, "impulse produced no output");
        assert!(late < early, "tail not decaying: {late} >= {early}");
        assert!(late > 0.0, "tail died completely at max decay");
        // No blow-up at decay 99: the unitary mixer plus fb < 1 bound the
        // circulating energy by the injection energy, so the peak stays low.
        let peak = outs.iter().cloned().fold(0.0f32, f32::max);
        assert!(peak <= 4.0, "reverb blew up: peak {peak}");
    }
}