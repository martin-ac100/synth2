//! Pure patch-editing helpers shared by the server and the TUI.

use crate::dx7::patch::{NUM_OPS, OperatorPatch, Patch};

/// Editable per-operator fields: (label, min, max).
pub const OP_FIELDS: [(&str, i32, i32); 22] = [
    ("Freq Coarse", 0, 31),
    ("Freq Fine", 0, 99),
    ("Detune", -7, 7),
    ("Rate 1 · A", 0, 99),
    ("Rate 2 · D", 0, 99),
    ("Rate 3 · S", 0, 99),
    ("Rate 4 · R", 0, 99),
    ("Level 1", 0, 99),
    ("Level 2", 0, 99),
    ("Level 3", 0, 99),
    ("Level 4", 0, 99),
    ("Velocity", 0, 7),
    ("Ams · LFO", 0, 3),
    ("Waveform", 0, 35),
    ("Rate Scaling", 0, 7),
    ("KLS Break", 0, 99),
    ("KLS L Depth", 0, 99),
    ("KLS R Depth", 0, 99),
    ("KLS L Curve", 0, 3),
    ("KLS R Curve", 0, 3),
    ("Output Level", 0, 99),
    ("Fixed Freq", 0, 10000),
];

/// Editable LFO fields: (label, min, max).
pub const LFO_FIELDS: [(&str, i32, i32); 5] = [
    ("Speed", 0, 99),
    ("Delay", 0, 99),
    ("Amd", 0, 99),
    ("Pmd", 0, 99),
    ("Wave", 0, 5),
];

/// Display names for LFO waves.
pub const LFO_WAVE_NAMES: [&str; 6] = ["tri", "saw↓", "saw↑", "sqr", "sine", "S&H"];

/// Editable voice-level FX fields: (label, min, max). These live on the
/// Patch rather than on an operator, and are edited through POST /api/patch
/// (the TUI's Voice & FX section drives them with the same arrow keys as the
/// LFO fields — see `voice_get`/`voice_set` below).
pub const FX_FIELDS: [(&str, i32, i32); 5] = [
    ("Reverb Mix", 0, 99),
    ("Reverb Decay", 0, 99),
    ("Reverb Damp", 0, 99),
    ("Chorus Mix", 0, 99),
    ("Osc Key Sync", 0, 1),
];

/// JSON body keys for POST /api/patch, index-aligned with FX_FIELDS.
pub const FX_KEYS: [&str; 5] = [
    "reverb_mix",
    "reverb_decay",
    "reverb_damp",
    "chorus_mix",
    "osc_key_sync",
];

/// Total fields in the combined voice list (LFO fields first, then FX).
pub const fn voice_field_count() -> usize {
    LFO_FIELDS.len() + FX_FIELDS.len()
}

/// Label/range of combined voice field `i` (0..LFO_FIELDS.len() = LFO,
/// above that = FX).
pub const fn voice_field(i: usize) -> (&'static str, i32, i32) {
    if i < LFO_FIELDS.len() {
        LFO_FIELDS[i]
    } else {
        FX_FIELDS[i - LFO_FIELDS.len()]
    }
}

/// Get combined voice field `i` from a patch.
pub fn voice_get(p: &Patch, i: usize) -> i32 {
    if i < LFO_FIELDS.len() {
        lfo_get(p, i)
    } else {
        fx_get(p, i - LFO_FIELDS.len())
    }
}

/// Set combined voice field `i` (clamped to its range).
pub fn voice_set(p: &mut Patch, i: usize, v: i32) {
    if i < LFO_FIELDS.len() {
        lfo_set(p, i, v);
    } else {
        fx_set(p, i - LFO_FIELDS.len(), v);
    }
}

/// Get voice-level FX field `i` as i32.
pub fn fx_get(p: &Patch, i: usize) -> i32 {
    match i {
        0 => p.reverb_mix as i32,
        1 => p.reverb_decay as i32,
        2 => p.reverb_damp as i32,
        3 => p.chorus_mix as i32,
        4 => p.osc_key_sync as i32,
        _ => 0,
    }
}

/// Set voice-level FX field `i` (clamped to its range).
pub fn fx_set(p: &mut Patch, i: usize, v: i32) {
    let (_, lo, hi) = FX_FIELDS[i.min(FX_FIELDS.len() - 1)];
    let v = v.clamp(lo, hi);
    match i {
        0 => p.reverb_mix = v as u8,
        1 => p.reverb_decay = v as u8,
        2 => p.reverb_damp = v as u8,
        3 => p.chorus_mix = v as u8,
        4 => p.osc_key_sync = v != 0,
        _ => {}
    }
}

/// Get operator field `i` as i32.
pub fn field_get(op: &OperatorPatch, i: usize) -> i32 {
    match i {
        0 => op.freq_coarse as i32,
        1 => op.freq_fine as i32,
        2 => op.detune as i32,
        3 => op.rate1 as i32,
        4 => op.rate2 as i32,
        5 => op.rate3 as i32,
        6 => op.rate4 as i32,
        7 => op.level1 as i32,
        8 => op.level2 as i32,
        9 => op.level3 as i32,
        10 => op.level4 as i32,
        11 => op.velocity as i32,
        12 => op.ams as i32,
        13 => op.waveform as i32,
        14 => op.rate_scaling as i32,
        15 => op.kls_breakpoint as i32,
        16 => op.kls_left_depth as i32,
        17 => op.kls_right_depth as i32,
        18 => op.kls_left_curve as i32,
        19 => op.kls_right_curve as i32,
        20 => op.output_level as i32,
        21 => op.fixed_freq_hz as i32,
        _ => 0,
    }
}

/// Set operator field `i` (clamped to its range).
pub fn field_set(op: &mut OperatorPatch, i: usize, v: i32) {
    let (_, lo, hi) = OP_FIELDS[i.min(OP_FIELDS.len() - 1)];
    let v = v.clamp(lo, hi);
    match i {
        0 => op.freq_coarse = v as u8,
        1 => op.freq_fine = v as u8,
        2 => op.detune = v as i8,
        3 => op.rate1 = v as u8,
        4 => op.rate2 = v as u8,
        5 => op.rate3 = v as u8,
        6 => op.rate4 = v as u8,
        7 => op.level1 = v as u8,
        8 => op.level2 = v as u8,
        9 => op.level3 = v as u8,
        10 => op.level4 = v as u8,
        11 => op.velocity = v as u8,
        12 => op.ams = v as u8,
        13 => op.waveform = v as u8,
        14 => op.rate_scaling = v as u8,
        15 => op.kls_breakpoint = v as u8,
        16 => op.kls_left_depth = v as u8,
        17 => op.kls_right_depth = v as u8,
        18 => op.kls_left_curve = v as u8,
        19 => op.kls_right_curve = v as u8,
        20 => op.output_level = v as u8,
        // Fixed frequency in Hz; 0 keeps the operator in ratio mode. The
        // range here (0..=10000) matches sanitize()'s legal band.
        21 => op.fixed_freq_hz = v as f32,
        _ => {}
    }
}

/// Get LFO field `i` as i32.
pub fn lfo_get(p: &Patch, i: usize) -> i32 {
    match i {
        0 => p.lfo_speed as i32,
        1 => p.lfo_delay as i32,
        2 => p.lfo_amd as i32,
        3 => p.lfo_pmd as i32,
        4 => p.lfo_wave as i32,
        _ => 0,
    }
}

/// Set LFO field `i` (clamped to its range).
pub fn lfo_set(p: &mut Patch, i: usize, v: i32) {
    let (_, lo, hi) = LFO_FIELDS[i.min(LFO_FIELDS.len() - 1)];
    let v = v.clamp(lo, hi);
    match i {
        0 => p.lfo_speed = v as u8,
        1 => p.lfo_delay = v as u8,
        2 => p.lfo_amd = v as u8,
        3 => p.lfo_pmd = v as u8,
        4 => p.lfo_wave = v as u8,
        _ => {}
    }
}

/// Apply a set of operator field edits to a patch (helper for tests and
/// clients). `edits` pairs are (op, field, value).
pub fn apply_op_edits(p: &mut Patch, edits: &[(usize, usize, i32)]) {
    for &(op_i, field_i, value) in edits {
        if op_i < NUM_OPS {
            let op = &mut p.operators[op_i];
            field_set(op, field_i, value);
        }
    }
}

/// File-name-safe uppercase form of a patch name.
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        "PATCH".into()
    } else {
        cleaned.to_ascii_uppercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dx7::patch::Patch;

    #[test]
    fn field_clamped_to_range() {
        let mut op = OperatorPatch::default();
        field_set(&mut op, 0, 99);
        assert_eq!(op.freq_coarse, 31);
        field_set(&mut op, 2, 99);
        assert_eq!(op.detune, 7);
        field_set(&mut op, 2, -99);
        assert_eq!(op.detune, -7);
        field_set(&mut op, 13, 99);
        assert_eq!(op.waveform, 35, "waveform clamps at 35 (pulse 25%)");
        field_set(&mut op, 14, 99);
        assert_eq!(op.rate_scaling, 7, "KRS depth clamps at 7");
        field_set(&mut op, 18, 99);
        assert_eq!(op.kls_left_curve, 3, "KLS curve clamps at 3");
        field_set(&mut op, 19, 99);
        assert_eq!(op.kls_right_curve, 3, "KLS curve clamps at 3");
    }

    #[test]
    fn output_level_and_fixed_freq_clamp_to_range() {
        let mut op = OperatorPatch::default();
        // Output level: 0..=99 like every other u8 level field.
        field_set(&mut op, 20, 150);
        assert_eq!(op.output_level, 99);
        field_set(&mut op, 20, -5);
        assert_eq!(op.output_level, 0);
        field_set(&mut op, 20, 76);
        assert_eq!(field_get(&op, 20), 76);
        // Fixed frequency: 0..=10000 Hz, 0 = ratio mode.
        field_set(&mut op, 21, 20000);
        assert_eq!(op.fixed_freq_hz, 10000.0);
        field_set(&mut op, 21, -100);
        assert_eq!(op.fixed_freq_hz, 0.0);
        field_set(&mut op, 21, 110);
        assert_eq!(field_get(&op, 21), 110);
        assert_eq!(op.fixed_freq_hz, 110.0);
    }

    #[test]
    fn field_get_set_roundtrip() {
        let mut op = OperatorPatch::default();
        for i in 0..OP_FIELDS.len() {
            let (_, lo, hi) = OP_FIELDS[i];
            field_set(&mut op, i, hi);
            assert_eq!(field_get(&op, i), hi, "field {i}");
            field_set(&mut op, i, lo);
            assert_eq!(field_get(&op, i), lo, "field {i}");
        }
    }

    #[test]
    fn lfo_clamped_and_roundtrip() {
        let mut p = Patch::default();
        for i in 0..LFO_FIELDS.len() {
            let (_, lo, hi) = LFO_FIELDS[i];
            lfo_set(&mut p, i, hi);
            assert_eq!(lfo_get(&p, i), hi, "field {i}");
            lfo_set(&mut p, i, 500);
            assert_eq!(lfo_get(&p, i), hi, "field {i} clamped");
            lfo_set(&mut p, i, -50);
            assert_eq!(lfo_get(&p, i), lo, "field {i} clamped");
        }
    }

    #[test]
    fn fx_fields_clamped_and_roundtrip() {
        let mut p = Patch::default();
        for i in 0..FX_FIELDS.len() {
            let (_, lo, hi) = FX_FIELDS[i];
            fx_set(&mut p, i, hi);
            assert_eq!(fx_get(&p, i), hi, "field {i}");
            fx_set(&mut p, i, 500);
            assert_eq!(fx_get(&p, i), hi, "field {i} clamped");
            fx_set(&mut p, i, -50);
            assert_eq!(fx_get(&p, i), lo, "field {i} clamped");
        }
        // Osc Key Sync is a 0/1 flag: any nonzero value is "on".
        fx_set(&mut p, 4, 7);
        assert!(p.osc_key_sync);
        fx_set(&mut p, 4, 0);
        assert!(!p.osc_key_sync);
    }

    #[test]
    fn voice_fields_route_lfo_then_fx() {
        let mut p = Patch::default();
        assert_eq!(voice_field_count(), LFO_FIELDS.len() + FX_FIELDS.len());
        // Indices below the LFO block edit LFO fields, above it the FX block.
        assert_eq!(voice_field(0).0, "Speed");
        assert_eq!(voice_field(LFO_FIELDS.len()).0, "Reverb Mix");
        voice_set(&mut p, 3, 42); // lfo_pmd
        assert_eq!(p.lfo_pmd, 42);
        voice_set(&mut p, LFO_FIELDS.len() + 3, 60); // chorus_mix
        assert_eq!(p.chorus_mix, 60);
        assert_eq!(voice_get(&p, LFO_FIELDS.len() + 3), 60);
        // Out-of-range field indices read as 0 and the count matches both
        // blocks.
        assert_eq!(field_get(&OperatorPatch::default(), OP_FIELDS.len()), 0);
    }

    #[test]
    fn sanitize_name_uppercases_and_cleans() {
        assert_eq!(sanitize_name("E.PIANO 1"), "E_PIANO_1");
        assert_eq!(sanitize_name("  "), "PATCH");
        assert_eq!(sanitize_name("a-b_c"), "A-B_C");
    }
}
