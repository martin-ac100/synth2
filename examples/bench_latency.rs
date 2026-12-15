//! Latency-budget bench: mimics the audio callback exactly — sustained
//! polyphony rendered in fixed period chunks — and reports the worst period
//! cost vs. the period budget. Usage: `cargo run [--release] --example bench_latency [preset]`

use synth2::dx7::patch::{Patch, PRESETS, POLYPHONY};
use synth2::engine::Engine;

fn main() {
    let rate = 44100.0;
    let args: Vec<String> = std::env::args().collect();
    let preset: usize = args.iter().position(|a| a == "--preset").and_then(|i| args.get(i + 1).and_then(|v| v.parse().ok())).unwrap_or(2);
    let patch: Patch = PRESETS[preset].clone();

    for &period in &[512u32, 1024, 2048] {
        let mut e = Engine::new(patch.clone());
        // Sustain a full chord stack (highest realistic load).
        for v in 0..POLYPHONY {
            e.note_on(48 + v as u8, 120);
        }
        let mut buf = vec![0.0f32; period as usize * 2];
        let mut worst = 0.0f64;
        let mut total = 0.0f64;
        let iters = 300;
        // Warm up envelopes into sustain so we measure steady-state cost.
        for _ in 0..20 {
            e.render(&mut buf, rate);
        }
        for _ in 0..iters {
            let t = std::time::Instant::now();
            e.render(&mut buf, rate);
            let el = t.elapsed().as_secs_f64() * 1000.0;
            worst = worst.max(el);
            total += el;
        }
        let budget_ms = 1000.0 * period as f64 / rate as f64;
        println!(
            "preset {:>2} {:<18} period {:>4} frames | budget {:>6.1} ms | avg {:>6.2} ms | worst {:>6.2} ms | {} voices | profile: {}",
            preset, patch.name, period, budget_ms, total / iters as f64, worst,
            e.active_voices(),
            if cfg!(debug_assertions) { "debug" } else { "release" }
        );
    }
}