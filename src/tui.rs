//! The ratatui TUI: a modern, dark-themed control surface for the synth.
//!
//! Layout: header strip, operator bank with envelope sparklines, algorithm
//! routing matrix, the selected operator's parameter editor, a filled
//! envelope graph, the LFO/voice section, and a help footer. All editing is
//! keyboard-driven and applies live to ringing notes.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Widget};
use ratatui::Frame;

use crate::dx7::algorithm::ALGORITHMS;
use crate::dx7::operator::EgTargets;
use crate::dx7::patch::{Patch, PRESETS};
use crate::engine::Engine;
use crate::midi::MidiStatus;

// ---------------------------------------------------------------- theme ---

const BG: Color = Color::Rgb(24, 24, 37); // crust
const PANEL: Color = Color::Rgb(30, 30, 46); // base
const SEL: Color = Color::Rgb(49, 50, 68); // surface1
const BORDER: Color = Color::Rgb(69, 71, 90); // surface2
const TEXT: Color = Color::Rgb(205, 214, 244); // text
const DIM: Color = Color::Rgb(127, 132, 156); // overlay1
const ACCENT: Color = Color::Rgb(137, 220, 235); // sapphire
const ACCENT2: Color = Color::Rgb(245, 194, 231); // lavender
const GREEN: Color = Color::Rgb(166, 227, 161); // green
const RED: Color = Color::Rgb(243, 139, 168); // red
const YELLOW: Color = Color::Rgb(249, 226, 175); // yellow

fn border_style() -> Style {
    Style::new().fg(BORDER)
}

fn title_style() -> Style {
    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
}

fn panel(title: &str) -> Block<'_> {
    Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border_style())
        .style(Style::new().bg(PANEL))
        .title(Line::from(vec![Span::styled(
            format!(" {title} "),
            title_style(),
        )]))
}

// ------------------------------------------------------------- fields ---

/// Editable per-operator fields: (label, min, max).
pub const OP_FIELDS: [(&str, i32, i32); 14] = [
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
    ("Waveform", 0, 32),
];

/// Editable LFO fields: (label, min, max).
pub const LFO_FIELDS: [(&str, i32, i32); 5] = [
    ("Speed", 0, 99),
    ("Delay", 0, 99),
    ("Amd", 0, 99),
    ("Pmd", 0, 99),
    ("Wave", 0, 5),
];

pub const LFO_WAVE_NAMES: [&str; 6] = ["tri", "saw↓", "saw↑", "sqr", "sine", "S&H"];

const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Get operator field `i` as i32.
pub fn field_get(op: &crate::dx7::patch::OperatorPatch, i: usize) -> i32 {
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
        _ => 0,
    }
}

/// Set operator field `i` (clamped to its range).
pub fn field_set(op: &mut crate::dx7::patch::OperatorPatch, i: usize, v: i32) {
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

// ---------------------------------------------------------------- app ----

/// A modal text prompt (save/load).
pub enum Prompt {
    /// Confirm saving the current patch under this file name.
    Save { file: String },
    /// Type a file name to load.
    Load { input: String },
}

/// The TUI application state.
pub struct App {
    pub engine: Arc<Mutex<Engine>>,
    pub midi: Arc<Mutex<MidiStatus>>,
    /// Selected operator 0..=5.
    pub sel_op: usize,
    /// Selected operator field 0..14.
    pub sel_field: usize,
    /// True when editing LFO/voice fields instead of operator fields.
    pub lfo_mode: bool,
    /// Selected LFO field 0..5 (used when `lfo_mode`).
    pub sel_lfo: usize,
    /// Status line message.
    pub message: String,
    /// Set when the user quits.
    pub quit: bool,
    /// Active modal prompt.
    pub prompt: Option<Prompt>,
    /// Audition note awaiting auto note-off: (note, started).
    pub audition: Option<(u8, Instant)>,
    /// How long the audition note is held (test-adjustable).
    pub audition_hold: Duration,
    /// Audio device description (set by main after stream start).
    pub device: String,
}

impl App {
    pub fn new(engine: Arc<Mutex<Engine>>, midi: Arc<Mutex<MidiStatus>>) -> Self {
        Self {
            engine,
            midi,
            sel_op: 0,
            sel_field: 0,
            lfo_mode: false,
            sel_lfo: 0,
            message: "ready".into(),
            quit: false,
            prompt: None,
            audition: None,
            audition_hold: Duration::from_millis(250),
            device: String::new(),
        }
    }

    /// Handle a key press. `modifiers` distinguishes Shift+Tab etc.
    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        // Modal prompts swallow all keys.
        if self.prompt.is_some() {
            self.handle_prompt_key(code);
            return;
        }
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char(c) if c.is_ascii_digit() && c != '0' => {
                self.sel_op = (c as usize - '0' as usize) - 1; // '1'..'6' -> 0..5
                self.sel_op = self.sel_op.min(5);
                self.lfo_mode = false;
            }
            KeyCode::Tab => {
                if modifiers.contains(KeyModifiers::SHIFT) {
                    self.sel_field = (self.sel_field + OP_FIELDS.len() - 1) % OP_FIELDS.len();
                } else {
                    self.sel_field = (self.sel_field + 1) % OP_FIELDS.len();
                }
                self.lfo_mode = false;
            }
            KeyCode::BackTab => {
                self.sel_field = (self.sel_field + OP_FIELDS.len() - 1) % OP_FIELDS.len();
                self.lfo_mode = false;
            }
            KeyCode::Left => self.adjust(-1),
            KeyCode::Right => self.adjust(1),
            KeyCode::Up => self.adjust(5),
            KeyCode::Down => self.adjust(-5),
            KeyCode::Char('[') => self.algo(-1),
            KeyCode::Char(']') => self.algo(1),
            KeyCode::Char('f') => self.feedback(-1),
            KeyCode::Char('F') => self.feedback(1),
            KeyCode::Char('l') => {
                self.lfo_mode = !self.lfo_mode;
                self.message = if self.lfo_mode {
                    "LFO edit — arrows adjust, l returns".into()
                } else {
                    "operator edit".into()
                };
            }
            KeyCode::Char('+') | KeyCode::Char('=') => self.volume(5),
            KeyCode::Char('-') => self.volume(-5),
            KeyCode::Char(',') => self.cycle_preset(-1),
            KeyCode::Char('.') => self.cycle_preset(1),
            KeyCode::Char('s') => self.open_save_prompt(),
            KeyCode::Char('o') => {
                self.prompt = Some(Prompt::Load { input: String::new() });
            }
            KeyCode::Char('r') => self.audition_note(),
            KeyCode::Esc => {
                self.lfo_mode = false;
                self.message = "ready".into();
            }
            _ => {}
        }
    }

    fn handle_prompt_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.prompt = None;
                self.message = "cancelled".into();
            }
            KeyCode::Enter => match self.prompt.take() {
                Some(Prompt::Save { file }) => self.do_save(&file),
                Some(Prompt::Load { input }) => self.do_load(&input),
                None => {}
            },
            KeyCode::Backspace => match &mut self.prompt {
                Some(Prompt::Save { file }) => {
                    file.pop();
                }
                Some(Prompt::Load { input }) => {
                    input.pop();
                }
                None => {}
            },
            KeyCode::Char(c) => {
                if !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ' ') {
                    return;
                }
                match &mut self.prompt {
                    Some(Prompt::Save { file }) => file.push(c),
                    Some(Prompt::Load { input }) => input.push(c),
                    None => {}
                }
            }
            _ => {}
        }
    }

    /// Per-frame housekeeping (audition release). Call from the main loop.
    pub fn tick(&mut self) {
        if let Some((note, started)) = self.audition {
            if started.elapsed() >= self.audition_hold {
                self.engine.lock().unwrap().note_off(note);
                self.audition = None;
            }
        }
    }

    /// Adjust the selected field by `delta` and apply live.
    fn adjust(&mut self, delta: i32) {
        let mut eng = self.engine.lock().unwrap();
        let mut p = eng.current_patch();
        if self.lfo_mode {
            let (_, lo, hi) = LFO_FIELDS[self.sel_lfo.min(LFO_FIELDS.len() - 1)];
            let v = (lfo_get(&p, self.sel_lfo) + delta).clamp(lo, hi);
            lfo_set(&mut p, self.sel_lfo, v);
        } else {
            let (_, lo, hi) = OP_FIELDS[self.sel_field.min(OP_FIELDS.len() - 1)];
            let op = &mut p.operators[self.sel_op.min(5)];
            let v = (field_get(op, self.sel_field) + delta).clamp(lo, hi);
            field_set(op, self.sel_field, v);
        }
        eng.apply_patch(p);
    }

    fn algo(&mut self, delta: i32) {
        let mut eng = self.engine.lock().unwrap();
        let mut p = eng.current_patch();
        let v = (p.algorithm as i32 + delta).clamp(0, 31);
        p.algorithm = v as u8;
        eng.apply_patch(p);
        self.message = format!("algorithm {}", v + 1);
    }

    fn feedback(&mut self, delta: i32) {
        let mut eng = self.engine.lock().unwrap();
        let mut p = eng.current_patch();
        let v = (p.feedback as i32 + delta).clamp(0, 7);
        p.feedback = v as u8;
        eng.apply_patch(p);
        self.message = format!("feedback {v}");
    }

    fn volume(&mut self, delta: i32) {
        let mut eng = self.engine.lock().unwrap();
        let mut p = eng.current_patch();
        let v = (p.volume as i32 + delta).clamp(0, 99);
        p.volume = v as u8;
        eng.apply_patch(p);
        self.message = format!("volume {v}");
    }

    fn cycle_preset(&mut self, dir: i32) {
        let eng = self.engine.lock().unwrap();
        let cur = eng.current_patch();
        let names: Vec<String> = PRESETS.iter().map(|p| p.name.clone()).collect();
        let idx = names.iter().position(|n| *n == cur.name).unwrap_or(0);
        let n = names.len() as i32;
        let next = ((idx as i32 + dir).rem_euclid(n)) as usize;
        let p = PRESETS[next].clone();
        self.message = format!("preset: {}", p.name);
        drop(eng);
        let mut eng = self.engine.lock().unwrap();
        eng.apply_patch(p);
    }

    fn audition_note(&mut self) {
        self.engine.lock().unwrap().note_on(60, 100);
        self.audition = Some((60, Instant::now()));
        self.message = "audition C4".into();
    }

    fn open_save_prompt(&mut self) {
        let name = self.engine.lock().unwrap().current_patch().name;
        let file = sanitize_name(&name);
        self.prompt = Some(Prompt::Save { file });
    }

    fn do_save(&mut self, file: &str) {
        let patch = self.engine.lock().unwrap().current_patch();
        let file = sanitize_name(file);
        let res = (|| -> Result<(), String> {
            std::fs::create_dir_all("patches").map_err(|e| e.to_string())?;
            let path = format!("patches/{file}.json");
            let json = serde_json::to_string_pretty(&patch).map_err(|e| e.to_string())?;
            std::fs::write(&path, json).map_err(|e| e.to_string())?;
            Ok(())
        })();
        self.message = match res {
            Ok(()) => format!("saved patches/{file}.json"),
            Err(e) => format!("save failed: {e}"),
        };
    }

    fn do_load(&mut self, input: &str) {
        if input.trim().is_empty() {
            self.message = "load: name required".into();
            return;
        }
        let path = format!("patches/{}.json", sanitize_name(input));
        let res = (|| -> Result<Patch, String> {
            let json = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let mut p: Patch = serde_json::from_str(&json).map_err(|e| e.to_string())?;
            p.sanitize();
            Ok(p)
        })();
        match res {
            Ok(p) => {
                let name = p.name.clone();
                self.engine.lock().unwrap().apply_patch(p);
                self.message = format!("loaded {name}");
            }
            Err(e) => self.message = format!("load failed: {e}"),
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

// --------------------------------------------------------------- draw ----

/// Render the whole UI into the frame.
pub fn ui(app: &App, f: &mut Frame) {
    let area = f.area();
    // Base background.
    f.render_widget(Block::new().style(Style::new().bg(BG)), area);

    let [header, main, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(10),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(app, f, header);

    let [left, right] = Layout::horizontal([Constraint::Percentage(36), Constraint::Min(40)])
        .areas(main);
    let [ops_panel, alg_panel] =
        Layout::vertical([Constraint::Min(9), Constraint::Min(9)]).areas(left);
    let [edit_panel, bottom] =
        Layout::vertical([Constraint::Percentage(56), Constraint::Min(9)]).areas(right);
    let [eg_panel, lfo_panel] =
        Layout::horizontal([Constraint::Percentage(46), Constraint::Min(30)]).areas(bottom);

    let patch = app.engine.lock().unwrap().current_patch();
    draw_operators(app, f, ops_panel, &patch);
    draw_algorithm(f, alg_panel, &patch);
    draw_editor(app, f, edit_panel, &patch);
    draw_eg(app, f, eg_panel, &patch);
    draw_voice_lfo(app, f, lfo_panel, &patch);
    draw_footer(app, f, footer);

    if app.prompt.is_some() {
        draw_prompt(app, f, area);
    }
}

fn draw_header(app: &App, f: &mut Frame, area: Rect) {
    let patch = app.engine.lock().unwrap().current_patch();
    let midi = app.midi.lock().unwrap().clone();
    let active = app.engine.lock().unwrap().active_voices();

    let recent = midi.last_at > 0
        && std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().saturating_sub(midi.last_at) < 2)
            .unwrap_or(false);

    let ports = if midi.ports.is_empty() {
        Span::styled(" no MIDI in ", Style::new().fg(DIM))
    } else {
        Span::styled(
            format!(" {} ports ", midi.ports.len()),
            Style::new().fg(GREEN),
        )
    };
    let lamp = if recent {
        Span::styled("● ", Style::new().fg(GREEN))
    } else {
        Span::styled("○ ", Style::new().fg(DIM))
    };

    let mut spans = vec![
        Span::styled(" ◆ SYNTH2 ", Style::new().fg(ACCENT2).add_modifier(Modifier::BOLD)),
        Span::styled("dx7 fm ", Style::new().fg(DIM)),
        Span::styled(
            format!(" {} ", patch.name),
            Style::new().fg(YELLOW).add_modifier(Modifier::BOLD),
        ),
        Span::styled("│ ", Style::new().fg(BORDER)),
        lamp,
        ports,
        Span::styled(format!("{} ev ", midi.events), Style::new().fg(DIM)),
    ];
    if !app.device.is_empty() {
        spans.push(Span::styled(
            format!("│ {} ", app.device),
            Style::new().fg(DIM),
        ));
    }
    spans.push(Span::styled(
        format!("│ {active} voices "),
        Style::new().fg(DIM),
    ));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_operators(app: &App, f: &mut Frame, area: Rect, patch: &Patch) {
    let alg = ALGORITHMS[(patch.algorithm as usize).min(31)];
    let mut lines: Vec<Line> = Vec::with_capacity(6);
    for i in 0..6 {
        let op = &patch.operators[i];
        let selected = !app.lfo_mode && app.sel_op == i;
        let base = if selected {
            Style::new().bg(SEL).fg(TEXT)
        } else {
            Style::new()
        };
        let marker = if selected { "▸ " } else { "  " };
        let role = if alg.carriers[i] {
            Span::styled("CAR ", Style::new().fg(GREEN).bg(if selected { SEL } else { PANEL }))
        } else {
            Span::styled("MOD ", Style::new().fg(DIM).bg(if selected { SEL } else { PANEL }))
        };
        let fb = alg.fb_src as usize == i;
        let ratio = crate::dx7::patch::Patch::coarse_ratio(op.freq_coarse)
            * crate::dx7::patch::Patch::fine_mult(op.freq_fine);
        let spark = eg_sparkline(op);
        let mut spans = vec![
            Span::styled(format!("{marker}OP{}", i + 1), base),
            role,
            Span::styled(
                format!(" {:>5} ", ratio),
                base.fg(if selected { ACCENT } else { TEXT }),
            ),
            Span::styled(format!("{spark} "), base.fg(ACCENT2)),
        ];
        if fb {
            spans.push(Span::styled("FB ", Style::new().fg(RED).bg(if selected { SEL } else { PANEL })));
        }
        lines.push(Line::from(spans));
    }
    let block = panel("OPERATORS");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

fn eg_sparkline(op: &crate::dx7::patch::OperatorPatch) -> String {
    let t = EgTargets::new(op);
    let pts = [
        t.l4,
        (t.l4 + t.l1) / 2.0,
        t.l1,
        (t.l1 + t.l2) / 2.0,
        t.l2,
        (t.l2 + t.l3) / 2.0,
        t.l3,
        0.0,
    ];
    pts.iter()
        .map(|&l| {
            let h = (l / 99.0 * 7.0).round().clamp(0.0, 7.0) as usize;
            BARS[h]
        })
        .collect()
}

fn draw_algorithm(f: &mut Frame, area: Rect, patch: &Patch) {
    let idx = (patch.algorithm as usize).min(31);
    let alg = ALGORITHMS[idx];
    let mut lines: Vec<Line> = Vec::with_capacity(9);
    lines.push(Line::from(vec![
        Span::styled(
            format!(" {:02}/32 ", idx + 1),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("fb {} ", patch.feedback),
            Style::new().fg(if patch.feedback > 0 { RED } else { DIM }),
        ),
        Span::styled("│ j→i ", Style::new().fg(DIM)),
    ]));
    // Column header.
    let mut hdr = vec![Span::styled("     ", Style::new())];
    for j in 0..6 {
        hdr.push(Span::styled(
            format!("{} ", j + 1),
            Style::new().fg(DIM),
        ));
    }
    lines.push(Line::from(hdr));
    for i in 0..6 {
        let mut row = vec![Span::styled(
            format!("OP{} ", i + 1),
            Style::new().fg(TEXT),
        )];
        for j in 0..6 {
            if alg.mod_matrix[i][j] {
                row.push(Span::styled(" ●", Style::new().fg(ACCENT2)));
                row.push(Span::styled(" ", Style::new()));
            } else {
                row.push(Span::styled(" ·", Style::new().fg(BORDER)));
                row.push(Span::styled(" ", Style::new()));
            }
        }
        let tag = if alg.carriers[i] {
            Span::styled("▶", Style::new().fg(GREEN))
        } else if alg.fb_src as usize == i {
            Span::styled("↺", Style::new().fg(RED))
        } else {
            Span::styled(" ", Style::new())
        };
        row.push(tag);
        lines.push(Line::from(row));
    }
    let block = panel("ALGORITHM");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_editor(app: &App, f: &mut Frame, area: Rect, patch: &Patch) {
    let op = &patch.operators[app.sel_op.min(5)];
    let title = format!("EDIT · OP{} {}", app.sel_op + 1, op.waveform_name());
    let mut lines: Vec<Line> = Vec::with_capacity(OP_FIELDS.len());
    for i in 0..OP_FIELDS.len() {
        let (label, _, hi) = OP_FIELDS[i];
        let val = field_get(op, i);
        let selected = !app.lfo_mode && app.sel_field == i;
        let style = if selected {
            Style::new().bg(SEL).fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(TEXT)
        };
        let hint = field_hint(i, val);
        lines.push(Line::from(vec![
            Span::styled(format!(" {:<13}", label), style),
            Span::styled(
                format!("{:>3}", val),
                Style::new().fg(ACCENT2).bg(if selected { SEL } else { PANEL }),
            ),
            Span::styled(
                format!(" {:>3}", hi),
                Style::new().fg(DIM).bg(if selected { SEL } else { PANEL }),
            ),
            Span::styled(format!("  {hint}"), style.fg(DIM)),
        ]));
    }
    let block = panel(&title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

/// Extra hint text for a field value (ratio, cents, wave name).
fn field_hint(i: usize, val: i32) -> String {
    match i {
        0 => format!("×{:.1}", crate::dx7::patch::Patch::coarse_ratio(val as u8)),
        1 => format!("×{:.2}", crate::dx7::patch::Patch::fine_mult(val as u8)),
        2 => format!(
            "{:+.0}¢",
            crate::dx7::patch::Patch::detune_cents(val as i8, crate::dx7::patch::A4_HZ)
        ),
        11 => format!("kvs {val}/7"),
        12 => format!("amd {val}/3"),
        13 => crate::dx7::patch::OperatorPatch::waveform_name_of(val as u8).to_string(),
        _ => String::new(),
    }
}

fn draw_eg(app: &App, f: &mut Frame, area: Rect, patch: &Patch) {
    let op = &patch.operators[app.sel_op.min(5)];
    let targets = EgTargets::new(op);
    let title = format!("ENVELOPE · OP{}", app.sel_op + 1);
    let block = panel(&title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(EgGraph { targets: &targets }, inner);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Filled envelope silhouette (A→D→S→R) as a custom widget.
struct EgGraph<'a> {
    targets: &'a EgTargets,
}

impl Widget for EgGraph<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let t = self.targets;
        let w = area.width as usize;
        let h = area.height as usize;
        if w < 3 || h < 3 {
            return;
        }
        let ta = if t.s1 > 0.0 { (t.l1 - t.l4).max(0.0) / t.s1 } else { 0.0 };
        let td = if t.s2 > 0.0 { (t.l2 - t.l1).max(0.0) / t.s2 } else { 0.0 };
        let ts = if t.s3 > 0.0 { (t.l3 - t.l2).max(0.0) / t.s3 } else { 0.0 };
        let tr = if t.s4 > 0.0 { t.l3.max(0.0) / t.s4 } else { 0.0 };
        let total = ta + td + ts + tr;

        // Baseline first.
        for x in 0..w {
            let cell = &mut buf[(area.x + x as u16, area.y + area.height - 1)];
            cell.set_symbol("▁");
            cell.set_style(Style::new().fg(BORDER).bg(PANEL));
        }
        if total <= 0.0 {
            return;
        }

        for x in 0..w {
            let time = total * (x as f32) / (w as f32 - 1.0);
            let level = if time < ta {
                lerp(t.l4, t.l1, time / ta.max(1e-9))
            } else if time < ta + td {
                lerp(t.l1, t.l2, (time - ta) / td.max(1e-9))
            } else if time < ta + td + ts {
                lerp(t.l2, t.l3, (time - ta - td) / ts.max(1e-9))
            } else {
                lerp(t.l3, 0.0, (time - ta - td - ts) / tr.max(1e-9))
            };
            let height = (level / 99.0 * (h as f32 - 1.0))
                .round()
                .clamp(0.0, (h - 1) as f32) as usize;
            for y in 0..=height {
                let frac = y as f32 / (h as f32 - 1.0);
                let color = if frac > 0.72 {
                    ACCENT2
                } else if frac > 0.4 {
                    ACCENT
                } else {
                    GREEN
                };
                let cell = &mut buf[(
                    area.x + x as u16,
                    area.y + (area.height - 1 - y as u16),
                )];
                cell.set_symbol("█");
                cell.set_style(Style::new().fg(color).bg(PANEL));
            }
        }

        // Segment markers positioned at each segment's midpoint.
        let marks = [
            ('A', ta / 2.0),
            ('D', ta + td / 2.0),
            ('S', ta + td + ts / 2.0),
            ('R', ta + td + ts + tr / 2.0),
        ];
        for (ch, at) in marks {
            let x = (at / total * (w as f32 - 1.0)).round() as usize;
            if x < w {
                let cell = &mut buf[(area.x + x as u16, area.y + area.height - 1)];
                cell.set_symbol(&ch.to_string());
                cell.set_style(Style::new().fg(DIM).bg(PANEL));
            }
        }
    }
}

fn draw_voice_lfo(app: &App, f: &mut Frame, area: Rect, patch: &Patch) {
    let mut lines: Vec<Line> = Vec::with_capacity(11);
    let kv = |label: &str, value: String, selected: bool, hint: &str| -> Line {
        let style = if selected {
            Style::new().bg(SEL).fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(TEXT)
        };
        Line::from(vec![
            Span::styled(format!(" {:<10}", label), style),
            Span::styled(
                format!("{:>7}", value),
                Style::new().fg(ACCENT2).bg(if selected { SEL } else { PANEL }),
            ),
            Span::styled(format!("  {hint}"), style.fg(DIM)),
        ])
    };
    lines.push(kv("Algorithm", format!("{:02}", patch.algorithm + 1), false, "[ ]"));
    lines.push(kv("Feedback", patch.feedback.to_string(), false, "f/F"));
    lines.push(kv("Volume", patch.volume.to_string(), false, "+/-"));
    lines.push(Line::from(Span::styled("─ LFO ─", Style::new().fg(DIM))));
    lines.push(kv("Speed", patch.lfo_speed.to_string(), app.lfo_mode && app.sel_lfo == 0, "l"));
    lines.push(kv("Delay", patch.lfo_delay.to_string(), app.lfo_mode && app.sel_lfo == 1, ""));
    lines.push(kv("Amd", patch.lfo_amd.to_string(), app.lfo_mode && app.sel_lfo == 2, ""));
    lines.push(kv("Pmd", patch.lfo_pmd.to_string(), app.lfo_mode && app.sel_lfo == 3, ""));
    let wave_name = LFO_WAVE_NAMES[(patch.lfo_wave as usize).min(5)].to_string();
    lines.push(kv("Wave", wave_name, app.lfo_mode && app.sel_lfo == 4, ""));
    let block = panel("VOICE / LFO");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_footer(app: &App, f: &mut Frame, area: Rect) {
    let help = "1-6 op · Tab field · ←→ ±1 · ↑↓ ±5 · [ ] alg · f/F fb · l lfo · +/- vol · ,. preset · s save · o load · r audition · q quit";
    let [help_area, msg_area] = Layout::horizontal([Constraint::Min(20), Constraint::Length(40)])
        .areas(area);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(help, Style::new().fg(DIM)))),
        help_area,
    );
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(" {} ", app.message),
            Style::new().fg(GREEN),
        ))),
        msg_area,
    );
}

fn draw_prompt(app: &App, f: &mut Frame, area: Rect) {
    let w = 56u16.min(area.width.saturating_sub(4));
    let h = 7u16;
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    // Dim the background.
    f.render_widget(
        Block::new().style(Style::new().bg(Color::Rgb(17, 17, 27))),
        area,
    );
    let (title, body) = match &app.prompt {
        Some(Prompt::Save { file }) => (
            "SAVE PATCH".to_string(),
            format!("Save as patches/{file}.json\n\nType name · Enter = save · Esc = cancel"),
        ),
        Some(Prompt::Load { input }) => (
            "LOAD PATCH".to_string(),
            format!("patches/{input}.json\n\nType name · Enter = load · Esc = cancel"),
        ),
        None => return,
    };
    let block = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(ACCENT))
        .style(Style::new().bg(PANEL))
        .title(Line::from(vec![Span::styled(
            format!(" {title} "),
            title_style(),
        )]));
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    f.render_widget(Paragraph::new(body), inner);
}

// Extending OperatorPatch with display helpers used above.
impl crate::dx7::patch::OperatorPatch {
    /// Waveform name for the editor title.
    pub fn waveform_name(&self) -> String {
        Self::waveform_name_of(self.waveform).to_string()
    }

    /// Waveform display name for a waveform index.
    pub fn waveform_name_of(w: u8) -> &'static str {
        match w {
            0 => "blank",
            1 => "sine",
            _ => "harm",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::sync::Arc;
    use std::sync::Mutex;

    fn test_app() -> App {
        let engine = Arc::new(Mutex::new(Engine::new(PRESETS[0].clone())));
        let midi = Arc::new(Mutex::new(MidiStatus::default()));
        App::new(engine, midi)
    }

    fn draw(app: &App) -> usize {
        let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
        let frame = terminal.draw(|f| ui(app, f)).unwrap();
        frame
            .buffer
            .content()
            .iter()
            .filter(|c| !c.symbol().trim().is_empty())
            .count()
    }

    #[test]
    fn draws_without_panic() {
        let app = test_app();
        assert!(draw(&app) > 100, "UI looks empty");
    }

    #[test]
    fn digit_selects_operator() {
        let mut app = test_app();
        app.handle_key(KeyCode::Char('4'), KeyModifiers::empty());
        assert_eq!(app.sel_op, 3);
        app.handle_key(KeyCode::Char('6'), KeyModifiers::empty());
        assert_eq!(app.sel_op, 5);
        app.handle_key(KeyCode::Char('1'), KeyModifiers::empty());
        assert_eq!(app.sel_op, 0);
    }

    #[test]
    fn tab_cycles_fields() {
        let mut app = test_app();
        for _ in 0..OP_FIELDS.len() {
            app.handle_key(KeyCode::Tab, KeyModifiers::empty());
        }
        assert_eq!(app.sel_field, 0);
        app.handle_key(KeyCode::Tab, KeyModifiers::empty());
        assert_eq!(app.sel_field, 1);
        app.handle_key(KeyCode::BackTab, KeyModifiers::empty());
        assert_eq!(app.sel_field, 0);
    }

    #[test]
    fn arrows_adjust_selected_field() {
        let mut app = test_app();
        // OP1 coarse starts at 1 (preset E.PIANO 1).
        let coarse = |app: &App| app.engine.lock().unwrap().current_patch().operators[0].freq_coarse;
        let before = coarse(&app);
        app.handle_key(KeyCode::Right, KeyModifiers::empty());
        assert_eq!(coarse(&app), before + 1);
        app.handle_key(KeyCode::Up, KeyModifiers::empty()); // +5
        assert_eq!(coarse(&app), before + 6);
        app.handle_key(KeyCode::Down, KeyModifiers::empty()); // -5
        assert_eq!(coarse(&app), before + 1);
    }

    #[test]
    fn algorithm_brackets() {
        let mut app = test_app();
        let before = app.engine.lock().unwrap().current_patch().algorithm;
        app.handle_key(KeyCode::Char(']'), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().algorithm, before + 1);
        app.handle_key(KeyCode::Char('['), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().algorithm, before);
    }

    #[test]
    fn volume_keys() {
        let mut app = test_app();
        let before = app.engine.lock().unwrap().current_patch().volume;
        app.handle_key(KeyCode::Char('+'), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().volume, before + 5);
        app.handle_key(KeyCode::Char('-'), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().volume, before);
    }

    #[test]
    fn preset_cycling() {
        let mut app = test_app();
        assert_eq!(app.engine.lock().unwrap().current_patch().name, PRESETS[0].name);
        app.handle_key(KeyCode::Char('.'), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().name, PRESETS[1].name);
        app.handle_key(KeyCode::Char(','), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().name, PRESETS[0].name);
        app.handle_key(KeyCode::Char(','), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().name, PRESETS[PRESETS.len() - 1].name);
    }

    #[test]
    fn lfo_mode_adjusts_lfo() {
        let mut app = test_app();
        app.handle_key(KeyCode::Char('l'), KeyModifiers::empty());
        assert!(app.lfo_mode);
        let before = app.engine.lock().unwrap().current_patch().lfo_speed;
        app.handle_key(KeyCode::Right, KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().current_patch().lfo_speed, before + 1);
        app.handle_key(KeyCode::Char('l'), KeyModifiers::empty());
        assert!(!app.lfo_mode);
    }

    #[test]
    fn save_prompt_is_editable() {
        let mut app = test_app();
        let base = sanitize_name(&PRESETS[0].name);
        app.handle_key(KeyCode::Char('s'), KeyModifiers::empty());
        // Backspace edits the prefilled name.
        app.handle_key(KeyCode::Backspace, KeyModifiers::empty());
        match &app.prompt {
            Some(Prompt::Save { file }) => assert_eq!(file, &base[..base.len() - 1]),
            _ => panic!("expected save prompt"),
        }
        // Typing appends.
        app.handle_key(KeyCode::Char('7'), KeyModifiers::empty());
        match &app.prompt {
            Some(Prompt::Save { file }) => assert!(file.ends_with('7')),
            _ => panic!("expected save prompt"),
        }
        // Escape cancels without writing anything.
        app.handle_key(KeyCode::Esc, KeyModifiers::empty());
        assert!(app.prompt.is_none());
    }

    #[test]
    fn load_prompt_cancel() {
        let mut app = test_app();
        app.handle_key(KeyCode::Char('o'), KeyModifiers::empty());
        assert!(matches!(app.prompt, Some(Prompt::Load { .. })));
        app.handle_key(KeyCode::Esc, KeyModifiers::empty());
        assert!(app.prompt.is_none());
    }

    #[test]
    fn audition_and_release() {
        let mut app = test_app();
        app.audition_hold = Duration::ZERO;
        app.handle_key(KeyCode::Char('r'), KeyModifiers::empty());
        assert_eq!(app.engine.lock().unwrap().active_voices(), 1);
        app.tick();
        // After the hold elapsed, the note was released: no key held anymore.
        assert!(app.audition.is_none());
        assert!(!app.engine.lock().unwrap().any_held());
    }

    #[test]
    fn sanitize_names() {
        assert_eq!(sanitize_name("E.PIANO 1"), "E_PIANO_1");
        assert_eq!(sanitize_name("  hello  "), "HELLO");
        assert_eq!(sanitize_name("..."), "PATCH");
    }

    #[test]
    fn draw_with_prompt_overlay() {
        let mut app = test_app();
        app.handle_key(KeyCode::Char('o'), KeyModifiers::empty());
        assert!(draw(&app) > 100);
    }
}