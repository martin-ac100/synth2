//! Pure patch-editing helpers shared by the server and the TUI.

use crate::dx7::patch::{NUM_OPS, OperatorPatch, Patch};

/// Editable per-operator fields: (label, min, max).
pub const OP_FIELDS: [(&str, i32, i32); 20] = [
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
    fn sanitize_name_uppercases_and_cleans() {
        assert_eq!(sanitize_name("E.PIANO 1"), "E_PIANO_1");
        assert_eq!(sanitize_name("  "), "PATCH");
        assert_eq!(sanitize_name("a-b_c"), "A-B_C");
    }
}
