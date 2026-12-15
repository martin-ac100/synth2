//! Render bench: times offline rendering of every preset through the engine.
//! Usage: `cargo run --release --example bench_presets [preset_index]`

use synth2::dx7::patch::PRESETS;
use synth2::engine::Engine;

fn main() {
    let rate = 44100.0;
    let frames = 2048usize;
    let iters = 500;
    let mut buf = vec![0.0f32; frames * 2];
    let mut scratch = vec![0.0f32; frames * 2];

    for (idx, preset) in PRESETS.iter().enumerate() {
        let mut e = Engine::new(preset.clone());
        // Fill polyphony for a realistic load (POLY PAD is index 2).
        for v in 0..16u8 {
            e.note_on(48 + v, 100);
        }
        // Warm up.
        for _ in 0..50 {
            for v in 0..16u8 {
                e.note_on(48 + v, 100);
            }
            e.render(&mut scratch, rate);
        }
        let t = std::time::Instant::now();
        for _ in 0..iters {
            // Re-trigger every iteration: keeps full polyphony active so the
            // timing reflects the real-time worst case, not a decaying tail.
            for v in 0..16u8 {
                e.note_on(48 + v, 100);
            }
            e.render(&mut buf, rate);
        }
        let elapsed = t.elapsed().as_secs_f64();
        let per_block_ms = elapsed * 1000.0 / iters as f64;
        println!(
            "preset {:>2} {:<14} {:>7.2} ms / 2048-frame block ({:>5.1} voices)",
            idx,
            preset.name,
            per_block_ms,
            e.active_voices()
        );
    }
}