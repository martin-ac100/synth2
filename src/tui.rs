//! The ratatui TUI: a modern, dark-themed control surface for the synth
//! server (synth2-server).
//!
//! Layout: header strip (banner, patch, voices/events, device), an operator
//! bank with envelope sparklines, the algorithm matrix (readable signal
//! chains), a field editor, an envelope graph, the Voice/FX panel (LFO +
//! reverb/chorus/key-sync) and a help footer. All editing is keyboard-
//! and mouse-driven and applies live to ringing notes; every command is an
//! HTTP call to the server — this process owns no audio or MIDI state.

use crossterm::event::{
    Event as CtEvent, KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Widget, Wrap};
use ratatui::Frame;

use crate::client::Client;
use crate::edit::{
    field_get, field_set, sanitize_name, voice_field, voice_get, voice_set, FX_KEYS,
    LFO_FIELDS, LFO_WAVE_NAMES, OP_FIELDS,
};
use crate::dx7::algorithm::ALGORITHMS;
use crate::dx7::bank::{factory_bank, GROUPS};
use crate::dx7::operator::EgTargets;
use crate::dx7::patch::{OperatorPatch, Patch};

// ---------------------------------------------------------------- theme ---

const BG: Color = Color::Rgb(24, 24, 37);
const PANEL: Color = Color::Rgb(30, 30, 46);
const SEL: Color = Color::Rgb(49, 50, 68);
const BORDER: Color = Color::Rgb(69, 71, 90);
const TEXT: Color = Color::Rgb(205, 214, 244);
const DIM: Color = Color::Rgb(127, 132, 156);
const ACCENT: Color = Color::Rgb(137, 220, 235);
const ACCENT2: Color = Color::Rgb(245, 194, 231);
const GREEN: Color = Color::Rgb(166, 227, 161);
const RED: Color = Color::Rgb(243, 139, 168);
const YELLOW: Color = Color::Rgb(249, 226, 175);

const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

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

/// Display name of a waveform index (0..=35).
///
/// Waveform 0 is blank and 1 is the pure sine; 2..=32 are sine variants
/// with deterministic harmonic colouring (see `build_waveform` in
/// dx7/operator.rs); 33..=35 are the sharp digital tables: saw, square
/// and pulse (25%). The names stay honest about what each table contains.
pub fn waveform_name_of(w: u8) -> &'static str {
    const NAMES: [&str; 36] = [
        "blank", "sine",
        "sine+2", "sine+3", "sine+4", "sine+5", "sine+6", "sine+7",
        "sine+8", "sine+9", "sine+10", "sine+11", "sine+12", "sine+13",
        "sine+14", "sine+15", "sine+16", "sine+17", "sine+18", "sine+19",
        "sine+20", "sine+21", "sine+22", "sine+23", "sine+24", "sine+25",
        "sine+26", "sine+27", "sine+28", "sine+29", "sine+30", "sine+31",
        "sine+32", "saw", "square", "pulse 25%",
    ];
    NAMES[w.min(35) as usize]
}

/// KLS curve names, indexed 0..=3.
const KLS_CURVES: [&str; 4] = ["-LIN", "-EXP", "+EXP", "+LIN"];

/// Display the KLS breakpoint byte (0..=99) as the MIDI note the scaling
/// hinge sits on. The engine hinge is `note = breakpoint + 17`, so byte 43
/// scales around C4 (MIDI 60).
pub fn kls_note_name(bp: u8) -> String {
    crate::midi::note_name((bp as i32 + 17).clamp(0, 127) as u8)
}

/// Display name for the operator envelope tail — small 4-segment sparkline.
fn eg_sparkline(op: &OperatorPatch) -> String {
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

/// Extra hint text for a field value (ratio, cents, wave name, KLS note).
fn field_hint(i: usize, val: i32) -> String {
    match i {
        0 => format!("×{:.1}", Patch::coarse_ratio(val as u8)),
        1 => format!("×{:.2}", Patch::fine_mult(val as u8)),
        2 => format!(
            "{:+.0}¢",
            Patch::detune_cents(val as i8, crate::dx7::patch::A4_HZ)
        ),
        11 => format!("kvs {val}/7"),
        12 => format!("amd {val}/3"),
        13 => waveform_name_of(val as u8).to_string(),
        15 => format!("hinge {}", kls_note_name(val.clamp(0, 99) as u8)),
        18 | 19 => KLS_CURVES[val.clamp(0, 3) as usize].to_string(),
        _ => String::new(),
    }
}

/// Inline value gauge next to a numeric field:
/// * unipolar (`lo == 0`): an 8-cell `█`/`░` bar filled proportionally;
/// * bipolar (`lo < 0`, e.g. Detune -7..+7): a 7-cell centred track
///   `───●───` whose dot shows the negative/center/positive offset.
fn value_gauge(val: i32, lo: i32, hi: i32) -> Span<'static> {
    if lo < 0 && hi > lo {
        let pos = (((val - lo) as f32 / (hi - lo) as f32) * 6.0).round() as i32;
        let pos = pos.clamp(0, 6) as usize;
        let mut s = String::new();
        for i in 0..7 {
            s.push(if i == pos { '●' } else { '─' });
        }
        Span::styled(format!(" {s}"), Style::new().fg(ACCENT2))
    } else if hi > 0 {
        let filled = ((val as f32 / hi as f32) * 8.0).round().clamp(0.0, 8.0) as usize;
        let mut s = String::new();
        for i in 0..8 {
            s.push(if i < filled { '█' } else { '░' });
        }
        Span::styled(format!(" {s}"), Style::new().fg(GREEN))
    } else {
        Span::raw("")
    }
}

// ---------------------------------------------------------- layout ---

/// Layout of the dashboard, recomputed every frame; stored so mouse events
/// can be hit-tested against the exact rects that were drawn.
#[derive(Clone)]
pub struct UiLayout {
    pub header: Rect,
    pub footer: Rect,
    pub ops: Rect,
    pub alg: Rect,
    pub edit: Rect,
    pub eg: Rect,
    pub lfo: Rect,
    pub ops_rows: Vec<Rect>,
    pub edit_rows: Vec<Rect>,
    pub lfo_rows: Vec<Rect>,
}

fn compute_layout(area: Rect, lfo_mode: bool) -> UiLayout {
    let [header, main, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(10),
        Constraint::Length(1),
    ])
    .areas(area);
    let [left, right] = Layout::horizontal([Constraint::Percentage(36), Constraint::Min(40)]).areas(main);
    let [ops_panel, alg_panel] =
        Layout::vertical([Constraint::Min(9), Constraint::Min(9)]).areas(left);
    let [edit_panel, bottom] =
        Layout::vertical([Constraint::Percentage(56), Constraint::Min(9)]).areas(right);
    let [eg_panel, lfo_panel] =
        Layout::horizontal([Constraint::Percentage(46), Constraint::Min(30)]).areas(bottom);

    let ops_block = ops_panel.inner_rect();
    let ops_inner = Rect {
        x: ops_block.x + 1,
        y: ops_block.y + 1,
        width: ops_block.width.saturating_sub(2),
        height: ops_block.height.saturating_sub(2),
    };
    let ops_rows: Vec<Rect> = (0..6)
        .map(|i| {
            Rect {
                x: ops_inner.x,
                y: ops_inner.y + i as u16,
                width: ops_inner.width,
                height: 1,
            }
        })
        .collect();

    let edit_block = edit_panel.inner_rect();
    let edit_inner = Rect {
        x: edit_block.x + 1,
        y: edit_block.y + 1,
        width: edit_block.width.saturating_sub(2),
        height: edit_block.height.saturating_sub(2),
    };
    let n_fields = if lfo_mode {
        crate::edit::voice_field_count()
    } else {
        OP_FIELDS.len()
    };
    let edit_rows: Vec<Rect> = (0..n_fields)
        .map(|i| {
            Rect {
                x: edit_inner.x,
                y: edit_inner.y + i as u16,
                width: edit_inner.width,
                height: 1,
            }
        })
        .collect();

    let lfo_block = lfo_panel.inner_rect();
    let lfo_inner = Rect {
        x: lfo_block.x + 1,
        y: lfo_block.y + 1,
        width: lfo_block.width.saturating_sub(2),
        height: lfo_block.height.saturating_sub(2),
    };
    let lfo_rows: Vec<Rect> = (0..crate::edit::voice_field_count())
        .map(|i| {
            Rect {
                x: lfo_inner.x,
                y: lfo_inner.y + i as u16,
                width: lfo_inner.width,
                height: 1,
            }
        })
        .collect();

    UiLayout {
        header,
        footer,
        ops: ops_panel,
        alg: alg_panel,
        edit: edit_panel,
        eg: eg_panel,
        lfo: lfo_panel,
        ops_rows,
        edit_rows,
        lfo_rows,
    }
}

/// Extend Rect with an inner region (1-cell padding for the panel border).
trait InnerRect {
    fn inner_rect(&self) -> Rect;
}

impl InnerRect for Rect {
    fn inner_rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            width: self.width.saturating_sub(2).max(1),
            height: self.height,
        }
    }
}

// ---------------------------------------------------------------- app ---

/// First field index shown when `count` fields are rendered into a panel of
/// `panel_height` rows (inside the border) with the selection at `sel`.
/// Sliding-window offset so the selected row is always visible.
pub fn edit_scroll_first(panel_height: u16, sel: usize, count: usize) -> usize {
    let visible = panel_height.saturating_sub(2) as usize; // borders
    if count <= visible || visible == 0 {
        return 0;
    }
    sel.saturating_sub(visible - 1).min(count - visible)
}

/// A modal prompt (save/load/rename/bank browser).
pub enum Prompt {
    /// Confirm saving the current patch under this file name.
    Save { file: String },
    /// Type a file name to load; `files` is the server's saved-patch list
    /// (GET /api/patches) and `cursor` highlights one entry while typing
    /// filters the list.
    Load { input: String, files: Vec<String>, cursor: usize },
    /// Rename the current patch (display name).
    Rename { input: String },
    /// Interactive bank browser: `group_idx` 0 = ALL, 1..=5 = GROUPS[0..=4];
    /// `cursor` indexes the filtered list; `filter` is a case-insensitive
    /// name substring.
    Bank { group_idx: usize, cursor: usize, filter: String },
}

/// Bank indices matching a group filter (`group_idx` 0 = all groups,
/// 1..=5 = [`GROUPS`][0..=4]) and a case-insensitive name filter, in bank
/// order. Shared by the browser modal and its tests.
pub fn bank_indices(bank: &[Patch], group_idx: usize, filter: &str) -> Vec<usize> {
    let filter = filter.to_ascii_lowercase();
    bank.iter()
        .enumerate()
        .filter(|(_, p)| {
            let group_ok = group_idx == 0
                || p.group == GROUPS[(group_idx - 1).min(GROUPS.len() - 1)];
            group_ok && (filter.is_empty() || p.name.to_ascii_lowercase().contains(&filter))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Indices into `files` whose name contains `input` (case-insensitive);
/// an empty `input` matches everything.
fn filtered_files(files: &[String], input: &str) -> Vec<usize> {
    let needle = input.to_ascii_lowercase();
    files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.to_ascii_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect()
}

/// The TUI application state.
pub struct App {
    pub client: Client,
    /// Last snapshot from the server (patch view).
    pub patch: Patch,
    /// Snapshot telemetry: voices, events, device, ports, last event.
    pub voices: usize,
    pub events: u64,
    pub last_event: String,
    pub last_at: u64,
    pub device: String,
    pub ports: usize,
    pub preset_index: Option<usize>,
    /// Cached instrument bank (full patches): fetched once from the server
    /// at startup, or the embedded factory bank when offline.
    pub bank: Vec<Patch>,
    /// Group filter for preset browsing: index into `GROUPS`, `None` = all.
    pub group: Option<usize>,
    /// Selected operator 0..=5.
    pub sel_op: usize,
    /// Selected operator field 0..19.
    pub sel_field: usize,
    /// True when editing LFO fields instead of operator fields.
    pub lfo_mode: bool,
    /// Selected LFO field 0..5 (used when `lfo_mode`).
    pub sel_lfo: usize,
    /// Status line message.
    pub message: String,
    /// Set when the user quits.
    pub quit: bool,
    /// Active modal prompt.
    pub prompt: Option<Prompt>,
    /// Operator clipboard for copy/paste (Shift+C / Shift+V).
    pub copied_op: Option<OperatorPatch>,
    /// Stashed envelope levels of muted operators (Shift+M); `Some` while
    /// the operator is muted (its four levels are zeroed).
    pub muted_levels: [Option<[u8; 4]>; 6],
    /// Sustain pedal latched (Space toggles, CC 64 on the server).
    pub sustain: bool,
    /// The note currently held by the QWERTY audition row (toggle: the same
    /// key releases it again).
    pub audition_note: Option<u8>,
    /// When the drag was started (for mouse scrub).
    pub drag_start: Option<(i16, i16)>,
    /// Layout stored by the draw loop, used by mouse hit-tests.
    pub last_layout: UiLayout,
}

impl App {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            patch: Patch::default(),
            voices: 0,
            events: 0,
            last_event: String::new(),
            last_at: 0,
            device: String::new(),
            ports: 0,
            preset_index: None,
            bank: factory_bank(),
            group: None,
            sel_op: 0,
            sel_field: 0,
            lfo_mode: false,
            sel_lfo: 0,
            message: "connecting…".into(),
            quit: false,
            prompt: None,
            copied_op: None,
            muted_levels: [None, None, None, None, None, None],
            sustain: false,
            audition_note: None,
            drag_start: None,
            last_layout: UiLayout::default(),
        }
    }

    /// Pull fresh state from the server and store the cached patch/telemetry.
    pub fn refresh(&mut self) {
        if let Some(s) = self.client.state() {
            if let Some(p) = s.get("patch") {
                if let Ok(patch) = serde_json::from_value::<Patch>(p.clone()) {
                    self.patch = patch;
                }
            }
            self.voices = s.get("voices").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            self.events = s.get("events").and_then(|v| v.as_u64()).unwrap_or(0);
            self.last_event = s
                .get("last_event")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            self.last_at = s.get("last_at").and_then(|v| v.as_u64()).unwrap_or(0);
            self.device = s.get("device").and_then(|v| v.as_str()).unwrap_or("").to_string();
            self.ports = s.get("ports").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            self.preset_index = s
                .get("preset_index")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            // Keep action messages ("op3 8", "preset: …") until the user
            // acts again; only settle to "ready" from connection states.
            if self.message.is_empty()
                || self.message == "connecting…"
                || self.message == "server offline"
            {
                self.message = "ready".into();
            }
        } else {
            self.message = "server offline".into();
        }
    }

    /// Cache the server's instrument bank (full patches) for optimistic
    /// local preset loading. Called once at startup; keeps the embedded
    /// factory bank when the server is unreachable.
    pub fn load_bank(&mut self) {
        let Some(v) = self.client.bank() else {
            return;
        };
        let Some(arr) = v.as_array() else {
            return;
        };
        let bank: Vec<Patch> = arr
            .iter()
            .filter_map(|e| e.get("patch"))
            .filter_map(|p| serde_json::from_value::<Patch>(p.clone()).ok())
            .collect();
        if !bank.is_empty() {
            self.message = format!("bank: {} instruments", bank.len());
            self.bank = bank;
        }
    }

    /// Handle a key press. `modifiers` distinguishes Shift+Tab etc.
    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        if self.prompt.is_some() {
            self.handle_prompt_key(code);
            return;
        }
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char(c) if c.is_ascii_digit() && c != '0' => {
                self.sel_op = (c as usize - '0' as usize) - 1;
                self.sel_op = self.sel_op.min(5);
                self.lfo_mode = false;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let n = self.field_count();
                let back = modifiers.contains(KeyModifiers::SHIFT) || code == KeyCode::BackTab;
                let step = if back { n - 1 } else { 1 };
                if self.lfo_mode {
                    self.sel_lfo = (self.sel_lfo + step) % n;
                } else {
                    self.sel_field = (self.sel_field + step) % n;
                }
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
                if self.lfo_mode {
                    self.sel_lfo = 0;
                }
                self.message = if self.lfo_mode {
                    "Voice/FX edit — arrows adjust".into()
                } else {
                    "operator edit".into()
                };
            }
            KeyCode::Char('+') | KeyCode::Char('=') => self.volume(5),
            KeyCode::Char('-') => self.volume(-5),
            KeyCode::Char(',') => self.cycle_preset(-1),
            KeyCode::Char('.') => self.cycle_preset(1),
            KeyCode::Char('g') => self.cycle_group(1),
            KeyCode::Char('G') => self.cycle_group(-1),
            KeyCode::Char('s') => self.open_save_prompt(),
            KeyCode::Char('o') => {
                // Saved-patch picker: list the server's patches/ contents so
                // the user can arrow through them or type a filter.
                let files = self.client.patches();
                self.prompt = Some(Prompt::Load { input: String::new(), files, cursor: 0 });
            }
            KeyCode::Char('r') => self.audition_note(),
            // QWERTY audition row: z x c v b n m -> C4 D4 E4 F4 G4 A4 B4.
            // Toggle: pressing the same key again releases the note.
            KeyCode::Char(c @ ('z' | 'x' | 'c' | 'v' | 'b' | 'n' | 'm')) => {
                const MAP: [(char, u8); 7] = [
                    ('z', 60), ('x', 62), ('c', 64), ('v', 65),
                    ('b', 67), ('n', 69), ('m', 71),
                ];
                let note = MAP.iter().find(|(k, _)| *k == c).map(|(_, n)| *n).unwrap_or(60);
                self.audition_key(note);
            }
            KeyCode::Char(' ') => self.toggle_sustain(),
            KeyCode::Char('!') => self.panic(),
            // Fast section jumps: e toggles Rate 1 <-> Level 1, t -> Freq Coarse.
            KeyCode::Char('e') => {
                self.lfo_mode = false;
                self.sel_field = if self.sel_field == 3 { 7 } else { 3 };
                self.message =
                    if self.sel_field == 3 { "Rate 1 · A".into() } else { "Level 1".into() };
            }
            KeyCode::Char('t') => {
                self.lfo_mode = false;
                self.sel_field = 0;
                self.message = "Freq Coarse".into();
            }
            // Shift utilities (lowercase belongs to the audition row).
            KeyCode::Char('C') => self.copy_op(),
            KeyCode::Char('V') => self.paste_op(),
            KeyCode::Char('M') => self.toggle_mute(),
            KeyCode::Char('N') => {
                let input = self.patch.name.clone();
                self.prompt = Some(Prompt::Rename { input });
            }
            KeyCode::Char('B') => {
                self.prompt = Some(Prompt::Bank { group_idx: 0, cursor: 0, filter: String::new() });
            }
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
                Some(Prompt::Load { input, .. }) => self.do_load(&input),
                Some(Prompt::Rename { input }) => self.do_rename(&input),
                Some(Prompt::Bank { group_idx, cursor, filter }) => {
                    match bank_indices(&self.bank, group_idx, &filter).get(cursor).copied() {
                        Some(i) => self.cycle_to(i),
                        None => self.message = "bank: no match".into(),
                    }
                }
                None => {}
            },
            // List navigation inside the bank browser and the load picker.
            KeyCode::Up => self.prompt_move(-1),
            KeyCode::Down => self.prompt_move(1),
            KeyCode::Left | KeyCode::Right => {
                if let Some(Prompt::Bank { group_idx, cursor, .. }) = &mut self.prompt {
                    let step = if code == KeyCode::Left { -1 } else { 1 };
                    *group_idx = (*group_idx as i32 + step).rem_euclid((GROUPS.len() + 1) as i32) as usize;
                    *cursor = 0;
                }
            }
            KeyCode::Backspace => match &mut self.prompt {
                Some(Prompt::Save { file }) => {
                    file.pop();
                }
                Some(Prompt::Load { input, .. }) => {
                    input.pop();
                }
                Some(Prompt::Rename { input }) => {
                    input.pop();
                }
                Some(Prompt::Bank { filter, cursor, .. }) => {
                    filter.pop();
                    *cursor = 0;
                }
                None => {}
            },
            KeyCode::Char(c) => {
                // In the bank browser, 'r' auditions the highlighted patch
                // instead of extending the filter.
                if c == 'r' && matches!(self.prompt, Some(Prompt::Bank { .. })) {
                    if let Some(i) = self.bank_highlight() {
                        self.cycle_to(i);
                        self.audition_key(60);
                    }
                    return;
                }
                if !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ' ' || c == '.') {
                    return;
                }
                match &mut self.prompt {
                    Some(Prompt::Save { file }) => file.push(c),
                    Some(Prompt::Load { input, cursor, .. }) => {
                        input.push(c);
                        *cursor = 0;
                    }
                    Some(Prompt::Rename { input }) => input.push(c),
                    Some(Prompt::Bank { filter, cursor, .. }) => {
                        filter.push(c);
                        *cursor = 0;
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    /// Bank-browser index of the highlighted patch (for audition), if any.
    fn bank_highlight(&self) -> Option<usize> {
        match &self.prompt {
            Some(Prompt::Bank { group_idx, cursor, filter }) => {
                bank_indices(&self.bank, *group_idx, filter).get(*cursor).copied()
            }
            _ => None,
        }
    }

    /// Move the list cursor in a modal prompt (wrapping): the bank browser
    /// moves its highlight; the load picker also fills in the typed name.
    fn prompt_move(&mut self, delta: i32) {
        match &mut self.prompt {
            Some(Prompt::Bank { cursor, group_idx, filter }) => {
                let n = bank_indices(&self.bank, *group_idx, filter).len() as i32;
                if n > 0 {
                    *cursor = (*cursor as i32 + delta).rem_euclid(n) as usize;
                }
            }
            Some(Prompt::Load { cursor, files, input }) => {
                let f = filtered_files(files, input);
                let n = f.len() as i32;
                if n > 0 {
                    *cursor = (*cursor as i32 + delta).rem_euclid(n) as usize;
                    *input = files[f[*cursor as usize]].clone();
                }
            }
            _ => {}
        }
    }

    /// Handle a mouse event.
    pub fn handle_mouse(&mut self, event: MouseEvent) {
        if self.prompt.is_some() {
            return;
        }
        let layout = self.last_layout.clone();
        let pos = (event.column as i16, event.row as i16);
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.drag_start = Some(pos);
                self.mouse_select(pos, &layout);
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some((sx, _sy)) = self.drag_start {
                    let dx = pos.0 - sx;
                    if dx.abs() >= 3 {
                        let step = if event.modifiers.contains(KeyModifiers::SHIFT) { 5 } else { 1 };
                        self.adjust((dx / 3) as i32 * step);
                        self.drag_start = Some(pos);
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.drag_start = None;
            }
            MouseEventKind::ScrollUp => self.wheel(pos, &layout, 1, event.modifiers),
            MouseEventKind::ScrollDown => self.wheel(pos, &layout, -1, event.modifiers),
            _ => {}
        }
    }

    /// Hover-aware scroll wheel: the panel under the cursor decides what the
    /// wheel edits — over the operator bank it cycles the selected operator,
    /// over the algorithm panel it steps the algorithm, over the Voice/FX
    /// panel it moves the voice selection, and over the field editor (or
    /// anywhere else) it scrubs the selected field's value (Shift = ±5).
    fn wheel(&mut self, pos: (i16, i16), layout: &UiLayout, dir: i32, mods: KeyModifiers) {
        let p = ratatui::layout::Position::new(pos.0 as u16, pos.1 as u16);
        if layout.ops.contains(p) {
            self.lfo_mode = false;
            self.sel_op = (self.sel_op as i32 + dir).rem_euclid(6) as usize;
            self.message = format!("OP{}", self.sel_op + 1);
        } else if layout.alg.contains(p) {
            self.algo(dir);
        } else if layout.lfo.contains(p) {
            self.lfo_mode = true;
            let n = crate::edit::voice_field_count() as i32;
            self.sel_lfo = (self.sel_lfo as i32 + dir).rem_euclid(n) as usize;
            let (label, _, _) = voice_field(self.sel_lfo);
            self.message = format!("{label}");
        } else {
            let step = if mods.contains(KeyModifiers::SHIFT) { 5 } else { 1 };
            self.adjust(dir * step);
        }
    }

    #[allow(dead_code)]
    fn in_edit_area(&self, pos: (i16, i16), layout: &UiLayout) -> bool {
        layout.edit.contains(ratatui::layout::Position::new(pos.0 as u16, pos.1 as u16))
    }

    fn mouse_select(&mut self, pos: (i16, i16), layout: &UiLayout) {
        let p = ratatui::layout::Position::new(pos.0 as u16, pos.1 as u16);
        if layout.edit.contains(p) {
            let count = self.field_count();
            let sel = if self.lfo_mode { self.sel_lfo } else { self.sel_field };
            let first = edit_scroll_first(layout.edit.height, sel, count);
            let inner_y = layout.edit.y + 1;
            let inner_h = layout.edit.height.saturating_sub(2) as usize;
            let last = (first + inner_h).min(count);
            for i in first..last {
                let y = inner_y + (i - first) as u16;
                if p.y == y && p.x >= layout.edit.x && p.x < layout.edit.x + layout.edit.width {
                    if self.lfo_mode {
                        self.sel_lfo = i;
                    } else {
                        self.sel_field = i.min(OP_FIELDS.len() - 1);
                    }
                    return;
                }
            }
            return;
        }
        if layout.lfo.contains(p) {
            for (i, row) in layout.lfo_rows.iter().enumerate() {
                if row.contains(p) {
                    self.lfo_mode = true;
                    self.sel_lfo = i.min(crate::edit::voice_field_count() - 1);
                    return;
                }
            }
        }
        if layout.ops.contains(p) {
            for (i, row) in layout.ops_rows.iter().enumerate() {
                if row.contains(p) {
                    self.sel_op = i.min(5);
                    self.lfo_mode = false;
                    return;
                }
            }
        }
    }

    /// Per-frame housekeeping (audition is now server-side).
    pub fn tick(&mut self) {}

    /// Number of fields in the current mode (voice mode spans LFO + FX).
    fn field_count(&self) -> usize {
        if self.lfo_mode {
            crate::edit::voice_field_count()
        } else {
            OP_FIELDS.len()
        }
    }

    /// Adjust the selected field by `delta` and apply live. The local patch
    /// is updated optimistically so the UI never lags behind the server.
    fn adjust(&mut self, delta: i32) {
        if self.lfo_mode {
            let i = self.sel_lfo.min(crate::edit::voice_field_count() - 1);
            let (label, lo, hi) = voice_field(i);
            let v = (voice_get(&self.patch, i) + delta).clamp(lo, hi);
            if v != voice_get(&self.patch, i) {
                voice_set(&mut self.patch, i, v);
                if i < LFO_FIELDS.len() {
                    let _ = self.client.lfo(i, v);
                } else {
                    // Voice-level FX fields ride POST /api/patch under their
                    // own JSON keys (see edit::FX_KEYS).
                    let key = FX_KEYS[i - LFO_FIELDS.len()];
                    let _ = self.client.patch(&serde_json::json!({ key: v }));
                }
                self.message = format!("{label} {v}");
            }
        } else {
            let (_, lo, hi) = OP_FIELDS[self.sel_field.min(OP_FIELDS.len() - 1)];
            let v = (field_get(&self.patch.operators[self.sel_op.min(5)], self.sel_field) + delta)
                .clamp(lo, hi);
            if v != field_get(&self.patch.operators[self.sel_op.min(5)], self.sel_field) {
                field_set(
                    &mut self.patch.operators[self.sel_op.min(5)],
                    self.sel_field,
                    v,
                );
                let _ = self.client.operator(self.sel_op, self.sel_field, v);
                self.message = format!("op{} {}", self.sel_op + 1, v);
            }
        }
    }

    fn algo(&mut self, delta: i32) {
        let v = (self.patch.algorithm as i32 + delta).clamp(0, 31) as u8;
        if v != self.patch.algorithm {
            self.patch.algorithm = v;
            let _ = self.client.patch(&serde_json::json!({ "algorithm": v }));
            self.message = format!("algorithm {}", v + 1);
        }
    }

    fn feedback(&mut self, delta: i32) {
        let v = (self.patch.feedback as i32 + delta).clamp(0, 7);
        if v as u8 != self.patch.feedback {
            self.patch.feedback = v as u8;
            let _ = self.client.patch(&serde_json::json!({ "feedback": v }));
            self.message = format!("feedback {v}");
        }
    }

    fn volume(&mut self, delta: i32) {
        let v = (self.patch.volume as i32 + delta).clamp(0, 99);
        if v as u8 != self.patch.volume {
            self.patch.volume = v as u8;
            let _ = self.client.patch(&serde_json::json!({ "volume": v }));
            self.message = format!("volume {v}");
        }
    }

    /// Load the bank instrument at `index` (optimistically local + server).
    fn cycle_to(&mut self, index: usize) {
        if let Some(patch) = self.bank.get(index) {
            self.patch = patch.clone();
            self.preset_index = Some(index);
            self.message = format!("preset: {}", patch.name);
        }
        let _ = self.client.preset(index);
    }

    /// Cycle presets, wrapping within the current group filter (`self.group`).
    fn cycle_preset(&mut self, dir: i32) {
        let idxs = self.group_indices();
        if idxs.is_empty() {
            return;
        }
        let cur = self
            .preset_index
            .and_then(|i| idxs.iter().position(|&x| x == i));
        let pos = match cur {
            Some(p) => (p as i32 + dir).rem_euclid(idxs.len() as i32) as usize,
            None => 0,
        };
        self.cycle_to(idxs[pos]);
    }

    /// Bank indices matching the current group filter (all when unset).
    fn group_indices(&self) -> Vec<usize> {
        self.bank
            .iter()
            .enumerate()
            .filter(|(_, p)| match self.group {
                Some(g) => p.group == GROUPS[g],
                None => true,
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Cycle the group filter and jump to the first instrument of that group.
    fn cycle_group(&mut self, dir: i32) {
        let n = GROUPS.len() as i32;
        let cur = match self.group {
            Some(g) => g as i32,
            // From "all": forward enters the first group, backward the last.
            None => {
                if dir > 0 {
                    -1
                } else {
                    n
                }
            }
        };
        let g = (cur + dir).rem_euclid(n) as usize;
        self.group = Some(g);
        if let Some(i) = self.bank.iter().position(|p| p.group == GROUPS[g]) {
            self.cycle_to(i);
            self.message = format!("group: {}", GROUPS[g]);
        }
    }

    fn audition_note(&mut self) {
        self.client.audition();
        self.message = "audition C4".into();
    }

    /// QWERTY audition row: toggle `note` — first press sounds it, the same
    /// key releases it; a different key releases the previous note first.
    fn audition_key(&mut self, note: u8) {
        if self.audition_note == Some(note) {
            let _ = self.client.note(note, 100, false);
            self.audition_note = None;
            self.message = format!("audition {} off", crate::midi::note_name(note));
        } else {
            if let Some(prev) = self.audition_note {
                let _ = self.client.note(prev, 100, false);
            }
            let _ = self.client.note(note, 100, true);
            self.audition_note = Some(note);
            self.message = format!("audition {}", crate::midi::note_name(note));
        }
    }

    /// Space: toggle the sustain pedal latches (CC 64 on the server).
    fn toggle_sustain(&mut self) {
        self.sustain = !self.sustain;
        let _ = self.client.sustain(self.sustain);
        self.message = if self.sustain { "sustain on".into() } else { "sustain off".into() };
    }

    /// '!': panic — release every voice.
    fn panic(&mut self) {
        self.client.all_notes_off();
        self.audition_note = None;
        self.message = "panic: all notes off".into();
    }

    /// Shift+C: copy the selected operator to the clipboard.
    fn copy_op(&mut self) {
        self.copied_op = Some(self.patch.operators[self.sel_op.min(5)].clone());
        self.message = format!("copied OP{}", self.sel_op + 1);
    }

    /// Shift+V: paste the clipboard onto the selected operator (all fields
    /// synced to the server).
    fn paste_op(&mut self) {
        match self.copied_op {
            None => self.message = "clipboard empty".into(),
            Some(op) => {
                let i = self.sel_op.min(5);
                self.patch.operators[i] = op;
                for f in 0..OP_FIELDS.len() {
                    let _ = self.client.operator(i, f, field_get(&op, f));
                }
                self.message = format!("pasted onto OP{}", i + 1);
            }
        }
    }

    /// Shift+M: mute/unmute the selected operator. Muting stashes its four
    /// envelope levels and zeroes them on the server; unmuting restores.
    fn toggle_mute(&mut self) {
        let i = self.sel_op.min(5);
        let levels = match self.muted_levels[i] {
            None => {
                let op = &self.patch.operators[i];
                let stashed = [op.level1, op.level2, op.level3, op.level4];
                self.muted_levels[i] = Some(stashed);
                for f in [7, 8, 9, 10] {
                    field_set(&mut self.patch.operators[i], f, 0);
                    let _ = self.client.operator(i, f, 0);
                }
                self.message = format!("OP{} muted", i + 1);
                return;
            }
            Some(stashed) => {
                self.muted_levels[i] = None;
                stashed
            }
        };
        for (f, v) in [(7, levels[0]), (8, levels[1]), (9, levels[2]), (10, levels[3])] {
            field_set(&mut self.patch.operators[i], f, v as i32);
            let _ = self.client.operator(i, f, v as i32);
        }
        self.message = format!("OP{} unmuted", i + 1);
    }

    fn open_save_prompt(&mut self) {
        let name = self.patch.name.clone();
        let file = sanitize_name(&name);
        self.prompt = Some(Prompt::Save { file });
    }

    fn do_save(&mut self, file: &str) {
        let file = sanitize_name(file);
        if let Some(res) = self.client.save(&file) {
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                self.message = format!("saved {}", res.get("file").and_then(|v| v.as_str()).unwrap_or(""));
            } else {
                self.message = "save failed".into();
            }
        } else {
            self.message = "save failed".into();
        }
    }

    fn do_load(&mut self, input: &str) {
        if input.trim().is_empty() {
            self.message = "load: name required".into();
            return;
        }
        if let Some(res) = self.client.load(input) {
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                if let Some(patch) = res.get("patch") {
                    if let Ok(p) = serde_json::from_value::<Patch>(patch.clone()) {
                        self.patch = p;
                    }
                }
                self.preset_index = None;
                self.message = format!("loaded {}", res.get("name").and_then(|v| v.as_str()).unwrap_or("?"));
            } else {
                self.message = "load failed".into();
            }
        } else {
            self.message = "load failed".into();
        }
    }

    fn do_rename(&mut self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.message = "rename: name required".into();
            return;
        }
        self.patch.name = name.clone();
        let _ = self.client.patch(&serde_json::json!({ "name": name }));
        self.message = format!("renamed {}", name);
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new(Client::new("127.0.0.1", 7777))
    }
}

impl App {
    pub fn __set_layout(&mut self, l: UiLayout) {
        self.last_layout = l;
    }
}

// Keep an `unsafe`-free, alloc-free placeholder so Clippy's lints stay happy.
impl Default for UiLayout {
    fn default() -> Self {
        UiLayout {
            header: Rect::default(),
            footer: Rect::default(),
            ops: Rect::default(),
            alg: Rect::default(),
            edit: Rect::default(),
            eg: Rect::default(),
            lfo: Rect::default(),
            ops_rows: Vec::new(),
            edit_rows: Vec::new(),
            lfo_rows: Vec::new(),
        }
    }
}

// ────────────────────────────────────────────── draw ──────────────────────

/// Render the whole UI into the frame.
pub fn ui(app: &mut App, f: &mut Frame) {
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(BG)), area);

    let layout = compute_layout(area, app.lfo_mode);
    app.__set_layout(layout.clone());

    draw_header(app, f, layout.header);
    draw_operators(app, f, layout.ops, &layout.ops_rows);
    draw_algorithm(f, layout.alg, &app.patch);
    draw_editor(app, f, layout.edit, &layout.edit_rows);
    draw_eg(app, f, layout.eg);
    draw_voice_lfo(app, f, layout.lfo, &layout.lfo_rows);
    draw_footer(app, f, layout.footer);

    if app.prompt.is_some() {
        draw_prompt(app, f, area);
    }
}

fn draw_header(app: &App, f: &mut Frame, area: Rect) {
    let patch = &app.patch;
    let recent = app.last_at > 0
        && std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().saturating_sub(app.last_at) < 2)
            .unwrap_or(false);

    let ports = if app.ports == 0 {
        Span::styled(" no MIDI in ", Style::new().fg(DIM))
    } else {
        Span::styled(
            format!(" {} ports ", app.ports),
            Style::new().fg(GREEN),
        )
    };
    let lamp = if recent {
        Span::styled("● ", Style::new().fg(GREEN))
    } else {
        Span::styled("○ ", Style::new().fg(DIM))
    };

    // "ORGAN 3/26": the loaded instrument's group and its position within it.
    let group_label = app.preset_index.and_then(|i| {
        let p = app.bank.get(i)?;
        let pos = 1 + app.bank.iter().take(i).filter(|q| q.group == p.group).count();
        let total = app.bank.iter().filter(|q| q.group == p.group).count();
        Some(format!(
            "{} {}/{} ",
            p.group.to_uppercase(),
            pos,
            total
        ))
    });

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
        Span::styled(format!("{} ev ", app.events), Style::new().fg(DIM)),
    ];
    if let Some(label) = group_label {
        spans.push(Span::styled(label, Style::new().fg(ACCENT)));
    }
    if app.sustain {
        spans.push(Span::styled(
            "│ SUSTAIN ",
            Style::new().fg(ACCENT2).add_modifier(Modifier::BOLD),
        ));
    }
    if !app.device.is_empty() {
        spans.push(Span::styled(
            format!("│ {} ", app.device),
            Style::new().fg(DIM),
        ));
    }
    spans.push(Span::styled(
        format!("│ {} voices ", app.voices),
        Style::new().fg(DIM),
    ));
    spans.push(Span::styled(
        "│ scroll/drag to edit",
        Style::new().fg(DIM),
    ));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_operators(app: &App, f: &mut Frame, area: Rect, _rows: &[Rect]) {
    let patch = &app.patch;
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
        let ratio = Patch::coarse_ratio(op.freq_coarse) * Patch::fine_mult(op.freq_fine);
        let spark = eg_sparkline(op);
        let mut spans = vec![
            Span::styled(format!("{marker}OP{}", i + 1), base),
            role,
            Span::styled(
                format!(" {:>5.2} ", ratio),
                base.fg(if selected { ACCENT } else { TEXT }),
            ),
            Span::styled(format!("{spark} "), base.fg(ACCENT2)),
        ];
        if fb {
            spans.push(Span::styled("FB ", Style::new().fg(RED).bg(if selected { SEL } else { PANEL })));
        }
        if app.muted_levels[i].is_some() {
            spans.push(Span::styled(
                "[MUTE] ",
                Style::new().fg(RED).add_modifier(Modifier::BOLD).bg(if selected { SEL } else { PANEL }),
            ));
        }
        lines.push(Line::from(spans));
    }
    let block = panel("OPERATORS");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

/// Greedy upstream chain from operator `start`: follow single modulators
/// into a `" ← n"` string; stop at branching points (`" ← a, b"`) or roots.
/// Returns the chain text and whether the chain ends on the feedback
/// operator (self-feedback, marked `[FB]` in the panel).
fn algo_chain(alg: &crate::dx7::algorithm::Algorithm, start: usize) -> (String, bool) {
    let mut out = String::new();
    let mut cur = start;
    let mut seen = [false; 6];
    seen[cur] = true;
    let mut ends_at_fb = false;
    loop {
        let mods: Vec<usize> = (0..6)
            .filter(|j| !seen[*j] && alg.mod_matrix[cur][*j])
            .collect();
        if mods.is_empty() {
            ends_at_fb = cur == alg.fb_src as usize;
            break;
        }
        if mods.len() == 1 {
            out.push_str(&format!(" ← {}", mods[0] + 1));
            seen[mods[0]] = true;
            cur = mods[0];
        } else {
            let names: Vec<String> = mods.iter().map(|m| format!("{}", m + 1)).collect();
            out.push_str(&format!(" ← {}", names.join(",")));
            break;
        }
    }
    (out, ends_at_fb)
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
    ]));
    // One readable signal chain per carrier: CAR 1 ← 2 ← 3 [FB].
    for c in 0..6 {
        if !alg.carriers[c] {
            continue;
        }
        let (chain, ends_fb) = algo_chain(&alg, c);
        let mut spans = vec![Span::styled(
            format!("CAR {}{}", c + 1, chain),
            Style::new().fg(GREEN),
        )];
        if ends_fb && patch.feedback > 0 {
            spans.push(Span::styled(
                " [FB]",
                Style::new().fg(RED).add_modifier(Modifier::BOLD),
            ));
        }
        lines.push(Line::from(spans));
    }
    let carriers: Vec<String> = (0..6)
        .filter(|c| alg.carriers[*c])
        .map(|c| format!("{}", c + 1))
        .collect();
    lines.push(Line::from(Span::styled(
        format!(
            "Carriers: {} | FB: OP{}→OP{}",
            carriers.join(", "),
            alg.fb_src + 1,
            alg.fb_dst + 1
        ),
        Style::new().fg(DIM),
    )));
    let block = panel("ALGORITHM");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }),
        inner,
    );
}

fn draw_editor(app: &App, f: &mut Frame, area: Rect, _rows: &[Rect]) {
    let title = if app.lfo_mode {
        "EDIT · VOICE".to_string()
    } else {
        format!(
            "EDIT · OP{} {}",
            app.sel_op + 1,
            waveform_name_of(app.patch.operators[app.sel_op.min(5)].waveform)
        )
    };
    let sel = if app.lfo_mode { app.sel_lfo } else { app.sel_field };
    let n = app.field_count();
    let first = edit_scroll_first(area.height, sel, n);
    let visible = area.height.saturating_sub(2) as usize;
    let last = (first + visible).min(n);
    let mut lines: Vec<Line> = Vec::with_capacity(last - first);
    for i in first..last {
        let (label, lo, hi) = if app.lfo_mode {
            voice_field(i)
        } else {
            OP_FIELDS[i]
        };
        let val = if app.lfo_mode {
            voice_get(&app.patch, i)
        } else {
            field_get(&app.patch.operators[app.sel_op.min(5)], i)
        };
        let selected = if app.lfo_mode {
            app.sel_lfo == i
        } else {
            app.sel_field == i
        };
        let style = if selected {
            Style::new().bg(SEL).fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(TEXT)
        };
        let hint = if app.lfo_mode {
            match i {
                0 => format!("{:.2}Hz", crate::dx7::operator::lfo_speed_to_hz(val as u8)),
                4 => LFO_WAVE_NAMES[val.clamp(0, 5) as usize].to_string(),
                i if i >= LFO_FIELDS.len() + 4 => {
                    if val != 0 { "on".to_string() } else { "off".to_string() }
                }
                _ => String::new(),
            }
        } else {
            field_hint(i, val)
        };
        lines.push(Line::from(vec![
            Span::styled(format!(" {:<13}", label), style),
            Span::styled(
                format!("{:>3}", val),
                Style::new().fg(ACCENT2).bg(if selected { SEL } else { PANEL }),
            ),
            Span::styled(format!(" {:>3}", hi), Style::new().fg(DIM).bg(if selected { SEL } else { PANEL })),
            value_gauge(val, lo, hi),
            Span::styled(format!("  {hint}"), style.fg(DIM)),
        ]));
    }
    let block = panel(&title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }),
        inner,
    );
}

/// Paint a single cell of the envelope graph. `x_px`/`y_px` are 0-based
/// offsets relative to `area` (left/top). Styled with a dark teal background
/// so the chart reads as a phosphor trace.
fn paint_cell(buf: &mut Buffer, area: Rect, x_px: u16, y_px: u16, fg: Color, ch: char) {
    let cx = area.x + x_px;
    let cy = area.y + y_px;
    if cx < area.x + area.width && cy < area.y + area.height {
        buf[(cx, cy)].set_style(Style::new().fg(fg).bg(Color::Rgb(20, 34, 26)));
        buf[(cx, cy)].set_char(ch);
    }
}

/// Filled envelope silhouette (A→D→S→R) as a custom widget.
struct EgGraph<'a> {
    targets: &'a EgTargets,
}

impl Widget for EgGraph<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 2 || area.height < 2 {
            return;
        }
        let w_px = area.width;
        let h_px = area.height;
        // Map a 0..=99 level to a row: 0 = bottom, 99 = top.
        let row_for = |level: f32| -> u16 {
            let l = level.clamp(0.0, 99.0) / 99.0;
            ((1.0 - l) * (h_px - 1) as f32).round() as u16
        };

        // Baseline.
        for x in 0..w_px {
            paint_cell(buf, area, x, h_px - 1, BORDER, '─');
        }

        let t = self.targets;

        // Attack: 0..10% width, floor → L1.
        let attack_w = (w_px / 10).max(1);
        for step in 0..=attack_w {
            let frac = step as f32 / attack_w.max(1) as f32;
            let level = t.l1 as f32 * frac;
            paint_cell(buf, area, step, row_for(level), GREEN, '▀');
        }
        let base_x = attack_w + 1;

        // Decay: 10%..30%, L1 → L2.
        let decay_w = (w_px / 5).max(1);
        for step in 0..=decay_w {
            let frac = step as f32 / decay_w.max(1) as f32;
            let level = t.l1 as f32 + (t.l2 as f32 - t.l1 as f32) * frac;
            paint_cell(buf, area, base_x + step, row_for(level), GREEN, '▀');
        }
        let base_x = base_x + decay_w + 1;

        // Sustain slope: 30%..50%, L2 → L3.
        let sus_w = (w_px / 5).max(1);
        for step in 0..=sus_w {
            let frac = step as f32 / sus_w.max(1) as f32;
            let level = t.l2 as f32 + (t.l3 as f32 - t.l2 as f32) * frac;
            paint_cell(buf, area, base_x + step, row_for(level), GREEN, '▀');
        }
        let base_x = base_x + sus_w + 1;

        // Release: remainder, L3 → L4.
        let rel_w = w_px.saturating_sub(base_x);
        for step in 0..=rel_w {
            let frac = step as f32 / rel_w.max(1) as f32;
            let level = t.l3 as f32 + (t.l4 as f32 - t.l3 as f32) * frac;
            paint_cell(buf, area, base_x + step, row_for(level), GREEN, '▀');
        }
    }
}

fn draw_eg(app: &App, f: &mut Frame, area: Rect) {
    let op = &app.patch.operators[app.sel_op.min(5)];
    let targets = EgTargets::new(op);
    let title = if app.lfo_mode {
        format!("ENVELOPE · LFO")
    } else {
        format!("ENVELOPE · OP{}", app.sel_op + 1)
    };
    let block = panel(&title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(EgGraph { targets: &targets }, inner);
}

/// The Voice & FX section: LFO fields first, then the voice-level FX fields
/// (reverb, chorus, osc key sync). One selection walks the whole list; the
/// arrow keys in voice mode (or the wheel over this panel) drive it.
fn draw_voice_lfo(app: &App, f: &mut Frame, area: Rect, _rows: &[Rect]) {
    let patch = &app.patch;
    let sel = app.sel_lfo;
    let n = crate::edit::voice_field_count();
    let first = edit_scroll_first(area.height, sel, n);
    let visible = area.height.saturating_sub(2) as usize;
    let last = (first + visible).min(n);
    let mut lines: Vec<Line> = Vec::with_capacity(last - first);
    for i in first..last {
        let (label, lo, hi) = voice_field(i);
        let val = voice_get(patch, i);
        let selected = app.lfo_mode && app.sel_lfo == i;
        let style = if selected {
            Style::new().bg(SEL).fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(TEXT)
        };
        let detail = match i {
            0 => format!("{:.1} Hz", crate::dx7::operator::lfo_speed_to_hz(val as u8)),
            4 => LFO_WAVE_NAMES[val.clamp(0, 5) as usize].to_string(),
            i if i == LFO_FIELDS.len() + 4 => {
                if val != 0 { "on".to_string() } else { "off".to_string() }
            }
            _ => String::new(),
        };
        let mut spans = vec![
            Span::styled(format!(" {:<12}", label), style),
            Span::styled(format!("{:>3}", val), Style::new().fg(ACCENT2).bg(if selected { SEL } else { PANEL })),
            Span::styled(format!(" {:>2}", hi), Style::new().fg(DIM).bg(if selected { SEL } else { PANEL })),
            value_gauge(val, lo, hi),
        ];
        // The detail column only appears when the panel is wide enough —
        // the gauge already conveys the value.
        let inner_w = area.width.saturating_sub(2) as i32;
        if !detail.is_empty() && inner_w >= 28 + detail.chars().count() as i32 + 1 {
            spans.push(Span::styled(format!("  {detail}"), style.fg(DIM)));
        }
        lines.push(Line::from(spans));
    }
    let block = panel("VOICE / FX");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }),
        inner,
    );
}

fn draw_footer(app: &App, f: &mut Frame, area: Rect) {
    let help = "1-6 op · Tab field · ←→↑↓ edit · [ ] alg · f/F fb · l voice/fx · +/- vol · g/G grp · ,. preset · s/o save/load · r aud · zxcvbnm notes · Space sus · ⇧C/V copy/paste · ⇧M mute · ⇧N rename · ⇧B bank · ! panic · q quit";
    let [help_area, msg_area] = Layout::horizontal([Constraint::Min(20), Constraint::Length(44)])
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

/// Body lines + title for the active modal prompt (list prompts include
/// their selectable entries).
fn build_prompt_body(app: &App) -> Option<(String, Vec<Line<'_>>)> {
    match &app.prompt {
        Some(Prompt::Save { file }) => Some((
            "SAVE PATCH".to_string(),
            vec![
                Line::from(format!("Save as patches/{file}.json")),
                Line::from(""),
                Line::from(Span::styled(
                    "Type name · Enter = save · Esc = cancel",
                    Style::new().fg(DIM),
                )),
            ],
        )),
        Some(Prompt::Load { input, files, cursor }) => {
            let f = filtered_files(files, input);
            let mut lines = vec![
                Line::from(format!("patches/{input}.json")),
                Line::from(""),
            ];
            // Up to five filtered entries around the cursor.
            let start = cursor.saturating_sub(2).min(f.len().saturating_sub(5));
            for (row, &fi) in f.iter().skip(start).take(5).enumerate() {
                let at_cursor = row + start == *cursor;
                let style = if at_cursor {
                    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(TEXT)
                };
                lines.push(Line::from(Span::styled(
                    format!("{}{}", if at_cursor { "▸ " } else { "  " }, files[fi]),
                    style,
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!(
                    "{} saved · ↑/↓ pick · type = filter · Enter load · Esc cancel",
                    f.len()
                ),
                Style::new().fg(DIM),
            )));
            Some(("LOAD PATCH".to_string(), lines))
        }
        Some(Prompt::Rename { input }) => Some((
            "RENAME PATCH".to_string(),
            vec![
                Line::from(format!("patches/{}.json", sanitize_name(input))),
                Line::from(""),
                Line::from(Span::styled(
                    "Type name · Enter = rename · Esc = cancel",
                    Style::new().fg(DIM),
                )),
            ],
        )),
        Some(Prompt::Bank { group_idx, cursor, filter }) => {
            // Group tabs: ALL + one per instrument group.
            let mut tabs = vec![Span::styled(" ", Style::new())];
            let mut names: Vec<String> = vec!["ALL".to_string()];
            names.extend(GROUPS.iter().map(|g| g.to_uppercase()));
            for (g, n) in names.iter().enumerate() {
                let style = if g == *group_idx {
                    Style::new().fg(BG).bg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(DIM)
                };
                tabs.push(Span::styled(format!(" {n} "), style));
            }
            let idxs = bank_indices(&app.bank, *group_idx, filter);
            let mut lines = vec![Line::from(tabs), Line::from("")];
            // Up to eight entries around the cursor.
            let start = cursor.saturating_sub(4).min(idxs.len().saturating_sub(8));
            for (row, &bi) in idxs.iter().skip(start).take(8).enumerate() {
                let p = &app.bank[bi];
                let at_cursor = row + start == *cursor;
                let style = if at_cursor {
                    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(TEXT)
                };
                lines.push(Line::from(Span::styled(
                    format!(
                        "{}{:<26} {}",
                        if at_cursor { "▸ " } else { "  " },
                        p.name,
                        p.group.to_uppercase()
                    ),
                    style,
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!(
                    "{} of {} · ↑/↓ pick · ←/→ group · r audition · type filter · Enter load · Esc close",
                    idxs.len(),
                    app.bank.len()
                ),
                Style::new().fg(DIM),
            )));
            Some(("BANK BROWSER".to_string(), lines))
        }
        None => None,
    }
}

fn draw_prompt(app: &App, f: &mut Frame, area: Rect) {
    // List prompts need more rows than the simple text ones.
    let (w, h) = match &app.prompt {
        Some(Prompt::Bank { .. }) => (68u16, 16u16),
        Some(Prompt::Load { .. }) => (56u16, 12u16),
        _ => (56u16, 7u16),
    };
    let w = w.min(area.width.saturating_sub(4));
    let h = h.min(area.height.saturating_sub(2));
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(
        Block::new().style(Style::new().bg(Color::Rgb(17, 17, 27))),
        area,
    );
    let Some((title, lines)) = build_prompt_body(app) else {
        return;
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
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }),
        inner,
    );
}

// ────────────────────────────────────────────── event mapping ---

/// Map a crossterm event to (kind, key/mouse) so the event loop can route it.
pub fn handle_event(app: &mut App, event: CtEvent) -> bool {
    match event {
        CtEvent::Key(kv) => {
            app.handle_key(kv.code, kv.modifiers);
            false
        }
        CtEvent::Mouse(me) => {
            app.handle_mouse(me);
            false
        }
        _ => false,
    }
}

// ────────────────────────────────────────────── tests ─────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// App pointed at a dead port: connections are refused immediately,
    /// so mutation paths exercise the optimistic local update without
    /// waiting on the server.
    fn offline_app() -> App {
        App::new(Client::new("127.0.0.1", 1))
    }

    #[test]
    fn quit_key_quits() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('q'), KeyModifiers::NONE);
        assert!(app.quit);
    }

    #[test]
    fn waveform_names_cover_every_index() {
        // Every waveform index 0..=35 must have a distinct, non-empty name
        // (the TUI shows these; a "?" or duplicate would hide a bug).
        let mut seen = std::collections::HashSet::new();
        for w in 0..=35u8 {
            let name = waveform_name_of(w);
            assert!(!name.is_empty() && name != "?", "wave {w} has no name");
            assert!(seen.insert(name), "wave {w} name '{name}' collides");
        }
        assert_eq!(waveform_name_of(33), "saw");
        assert_eq!(waveform_name_of(34), "square");
        assert_eq!(waveform_name_of(35), "pulse 25%");
    }

    #[test]
    fn tab_cycles_fields_within_mode() {
        let mut app = offline_app();
        app.sel_field = 0;
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.sel_field, 1);
        app.handle_key(KeyCode::Tab, KeyModifiers::SHIFT);
        assert_eq!(app.sel_field, 0);
        app.handle_key(KeyCode::BackTab, KeyModifiers::NONE);
        assert_eq!(app.sel_field, OP_FIELDS.len() - 1);
    }

    #[test]
    fn voice_mode_cycles_lfo_then_fx_fields() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        assert!(app.lfo_mode);
        // Five LFO fields followed by five voice-level FX fields.
        let n = crate::edit::voice_field_count();
        assert_eq!(n, 10);
        // Forward wraps from the last FX field back to the first LFO field.
        app.sel_lfo = n - 1;
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.sel_lfo, 0);
        // Backward wraps from the first LFO field to the last FX field.
        app.handle_key(KeyCode::Tab, KeyModifiers::SHIFT);
        assert_eq!(app.sel_lfo, n - 1);
        // Plain cycling crosses the LFO -> FX boundary at field 5.
        app.sel_lfo = 4;
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.sel_lfo, 5);
    }

    #[test]
    fn edit_scroll_keeps_selection_visible() {
        // 14-row panel: 12 visible field rows (minus borders).
        // Everything fits -> no scroll.
        assert_eq!(edit_scroll_first(14, 0, 14), 0);
        assert_eq!(edit_scroll_first(20, 13, 14), 0);
        // Selection near the end scrolls the window down so the selected
        // row is the last visible one.
        assert_eq!(edit_scroll_first(14, 13, 14), 2);
        assert_eq!(edit_scroll_first(14, 5, 14), 0);
        // Never scrolls past the last full window.
        assert_eq!(edit_scroll_first(14, 100, 14), 2);
        // Degenerate panel heights.
        assert_eq!(edit_scroll_first(0, 5, 14), 0);
        assert_eq!(edit_scroll_first(2, 5, 14), 0);
    }

    #[test]
    fn optimistic_adjust_updates_local_patch() {
        let mut app = offline_app();
        app.sel_op = 0;
        app.sel_field = 3; // Rate 1 · A — range 0..=99
        app.patch.operators[0].rate1 = 0;
        // A handful of cranks must move the local patch, not just the server.
        for _ in 0..10 {
            app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        }
        let op = &app.patch.operators[0];
        assert_eq!(field_get(op, 3), 10);
    }

    #[test]
    fn optimistic_adjust_clamps_to_range() {
        let mut app = offline_app();
        app.sel_op = 0;
        app.sel_field = 3; // Rate 1 · A — range 0..=99
        app.patch.operators[0].rate1 = 98;
        // 6 cranks must land at 99, never above.
        for _ in 0..6 {
            app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        }
        let op = &app.patch.operators[0];
        assert_eq!(field_get(op, 3), 99);
    }

    #[test]
    fn preset_cycle_walks_the_bank_locally() {
        let mut app = offline_app();
        // First '.' enters the bank at index 0; ',' wraps to the end.
        app.handle_key(KeyCode::Char('.'), KeyModifiers::NONE);
        assert_eq!(app.preset_index, Some(0));
        assert_eq!(app.patch.name, app.bank[0].name);
        app.handle_key(KeyCode::Char(','), KeyModifiers::NONE);
        assert_eq!(app.preset_index, Some(app.bank.len() - 1));
        assert_eq!(app.patch.name, app.bank[app.bank.len() - 1].name);
    }

    #[test]
    fn group_keys_jump_to_group_first_instrument() {
        let mut app = offline_app();
        // From "all": forward enters the first group (piano), backward the last.
        app.handle_key(KeyCode::Char('g'), KeyModifiers::NONE);
        assert_eq!(app.group, Some(0));
        assert_eq!(app.patch.group, "piano");
        assert_eq!(app.preset_index, Some(app.bank.iter().position(|p| p.group == "piano").unwrap()));
        app.handle_key(KeyCode::Char('G'), KeyModifiers::NONE);
        assert_eq!(app.group, Some(4)); // wraps piano -> synth
        assert_eq!(app.patch.group, "synth");
    }

    #[test]
    fn preset_cycle_stays_within_group_filter() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('g'), KeyModifiers::NONE); // piano
        let first = app.preset_index.unwrap();
        let piano_count = app.bank.iter().filter(|p| p.group == "piano").count();
        // Walk through the whole piano group and back: never leaves it.
        for _ in 0..piano_count {
            app.handle_key(KeyCode::Char('.'), KeyModifiers::NONE);
            assert_eq!(app.patch.group, "piano");
        }
        assert_eq!(app.preset_index, Some(first)); // wrapped around
        app.handle_key(KeyCode::Char(','), KeyModifiers::NONE);
        assert_eq!(app.patch.group, "piano");
        assert_eq!(app.preset_index, Some(first + piano_count - 1));
    }

    #[test]
    fn lfo_toggle_opens_lfo_mode() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        assert!(app.lfo_mode);
        app.patch.lfo_speed = 30;
        // Arrows now adjust LFO fields, not operator fields.
        app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(app.patch.lfo_speed, 31);
    }

    #[test]
    fn voice_mode_edits_fx_fields() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        assert!(app.lfo_mode);
        // The voice list spans LFO + FX: field 5 is Reverb Mix.
        app.sel_lfo = LFO_FIELDS.len();
        let v0 = app.patch.reverb_mix;
        app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(app.patch.reverb_mix, v0 + 1);
        assert_eq!(app.message, format!("Reverb Mix {}", v0 + 1));
        // The last voice field is Osc Key Sync (0/1): off -> on, clamped.
        app.patch.osc_key_sync = false;
        app.sel_lfo = crate::edit::voice_field_count() - 1;
        for _ in 0..4 {
            app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        }
        assert!(app.patch.osc_key_sync);
        assert_eq!(app.message, "Osc Key Sync 1");
    }

    #[test]
    fn output_level_and_fixed_freq_edit_via_op_fields() {
        let mut app = offline_app();
        app.sel_op = 0;
        // Field 20: Output Level — optimistic local edit + clamp at 99.
        app.sel_field = 20;
        app.patch.operators[0].output_level = 98;
        for _ in 0..4 {
            app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        }
        assert_eq!(app.patch.operators[0].output_level, 99);
        // Field 21: Fixed Freq — clamps at 10 kHz, 0 stays ratio mode.
        app.sel_field = 21;
        app.patch.operators[0].fixed_freq_hz = 9999.0;
        for _ in 0..3 {
            app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        }
        assert_eq!(app.patch.operators[0].fixed_freq_hz, 10000.0);
        app.handle_key(KeyCode::Left, KeyModifiers::NONE);
        assert_eq!(app.patch.operators[0].fixed_freq_hz, 9999.0);
    }

    #[test]
    fn save_prompt_opens_and_cancels() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        assert!(matches!(app.prompt, Some(Prompt::Save { .. })));
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.prompt.is_none());
        assert_eq!(app.message, "cancelled");
    }

    #[test]
    fn digit_selects_operator() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('3'), KeyModifiers::NONE);
        assert_eq!(app.sel_op, 2);
        app.handle_key(KeyCode::Char('6'), KeyModifiers::NONE);
        assert_eq!(app.sel_op, 5);
        app.handle_key(KeyCode::Char('7'), KeyModifiers::NONE);
        assert_eq!(app.sel_op, 5); // clamped to 5
    }

    #[test]
    fn feedback_and_volume_update_local_patch() {
        let mut app = offline_app();
        let v0 = app.patch.volume;
        app.handle_key(KeyCode::Char('+'), KeyModifiers::NONE);
        assert_eq!(app.patch.volume, v0 + 5);
        app.handle_key(KeyCode::Char('f'), KeyModifiers::NONE);
        assert_eq!(app.patch.feedback, 2); // 3 -> 2
        app.handle_key(KeyCode::Char('F'), KeyModifiers::NONE);
        assert_eq!(app.patch.feedback, 3);
    }

    #[test]
    fn kls_note_name_uses_the_engine_hinge() {
        // The engine hinge sits at MIDI note = breakpoint + 17, so byte 43
        // scales around C4 (MIDI 60).
        assert_eq!(kls_note_name(43), "C4");
        assert_eq!(kls_note_name(26), "G2"); // 26 + 17 = 43 = G2
        assert_eq!(kls_note_name(0), crate::midi::note_name(17));
        assert_eq!(kls_note_name(99), crate::midi::note_name(116));
    }

    fn scroll(col: u16, row: u16, up: bool, shift: bool) -> MouseEvent {
        MouseEvent {
            kind: if up {
                MouseEventKind::ScrollUp
            } else {
                MouseEventKind::ScrollDown
            },
            column: col,
            row: row,
            modifiers: if shift {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            },
        }
    }

    fn test_layout() -> UiLayout {
        UiLayout {
            header: Rect::new(0, 30, 80, 1),
            footer: Rect::new(0, 31, 80, 1),
            ops: Rect::new(0, 0, 20, 8),
            alg: Rect::new(0, 8, 20, 8),
            edit: Rect::new(20, 0, 40, 20),
            eg: Rect::new(20, 20, 20, 8),
            lfo: Rect::new(40, 20, 20, 8),
            ops_rows: vec![],
            edit_rows: vec![],
            lfo_rows: vec![],
        }
    }

    #[test]
    fn hover_wheel_routes_per_panel() {
        let mut app = offline_app();
        app.last_layout = test_layout();

        // Over ops: cycle the selected operator and exit lfo mode.
        app.lfo_mode = true;
        app.sel_op = 2;
        app.handle_mouse(scroll(2, 2, true, false));
        assert_eq!(app.sel_op, 3);
        assert!(!app.lfo_mode);
        app.handle_mouse(scroll(2, 2, false, false));
        assert_eq!(app.sel_op, 2);
        // Wraps around the bank.
        app.sel_op = 0;
        app.handle_mouse(scroll(2, 2, false, false));
        assert_eq!(app.sel_op, 5);

        // Over alg: step the algorithm.
        let a0 = app.patch.algorithm;
        app.handle_mouse(scroll(2, 10, true, false));
        assert_eq!(app.patch.algorithm, a0 + 1);
        app.handle_mouse(scroll(2, 10, false, false));
        assert_eq!(app.patch.algorithm, a0);

        // Over edit: scrub the selected field value (Shift = ±5).
        app.sel_op = 0;
        app.sel_field = 3; // Rate 1 · A, 0..=99
        app.patch.operators[0].rate1 = 10;
        app.handle_mouse(scroll(25, 5, true, false));
        assert_eq!(field_get(&app.patch.operators[0], 3), 11);
        app.handle_mouse(scroll(25, 5, true, true));
        assert_eq!(field_get(&app.patch.operators[0], 3), 16);
        app.handle_mouse(scroll(25, 5, false, false));
        assert_eq!(field_get(&app.patch.operators[0], 3), 15);

        // Over lfo: move the LFO selection and enter lfo mode.
        app.sel_lfo = 0;
        app.handle_mouse(scroll(45, 22, true, false));
        assert!(app.lfo_mode);
        assert_eq!(app.sel_lfo, 1);
    }

    #[test]
    fn copy_paste_operator_roundtrip() {
        let mut app = offline_app();
        app.sel_op = 0;
        app.patch.operators[0].freq_coarse = 4;
        app.patch.operators[0].level1 = 90;
        app.handle_key(KeyCode::Char('C'), KeyModifiers::SHIFT);
        assert!(app.copied_op.is_some());
        app.sel_op = 2;
        app.handle_key(KeyCode::Char('V'), KeyModifiers::SHIFT);
        assert_eq!(app.patch.operators[2].freq_coarse, 4);
        assert_eq!(app.patch.operators[2].level1, 90);
        // Pasting with an empty clipboard is a no-op.
        let mut app2 = offline_app();
        app2.handle_key(KeyCode::Char('V'), KeyModifiers::SHIFT);
        assert_eq!(app2.message, "clipboard empty");
    }

    #[test]
    fn mute_toggle_stashes_and_restores_levels() {
        let mut app = offline_app();
        app.sel_op = 1;
        app.patch.operators[1].level1 = 70;
        app.patch.operators[1].level2 = 50;
        app.handle_key(KeyCode::Char('M'), KeyModifiers::SHIFT);
        assert!(app.muted_levels[1].is_some());
        assert_eq!(app.patch.operators[1].level1, 0);
        assert_eq!(app.patch.operators[1].level2, 0);
        app.handle_key(KeyCode::Char('M'), KeyModifiers::SHIFT);
        assert!(app.muted_levels[1].is_none());
        assert_eq!(app.patch.operators[1].level1, 70);
        assert_eq!(app.patch.operators[1].level2, 50);
    }

    #[test]
    fn space_toggles_sustain() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert!(app.sustain);
        app.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert!(!app.sustain);
    }

    #[test]
    fn bang_panics_and_clears_audition() {
        let mut app = offline_app();
        app.audition_note = Some(60);
        app.handle_key(KeyCode::Char('!'), KeyModifiers::NONE);
        assert_eq!(app.audition_note, None);
        assert_eq!(app.message, "panic: all notes off");
    }

    #[test]
    fn qwerty_audition_row_toggles_notes() {
        let mut app = offline_app();
        // z = C4, m = B4.
        app.handle_key(KeyCode::Char('z'), KeyModifiers::NONE);
        assert_eq!(app.audition_note, Some(60));
        // Same key again releases it.
        app.handle_key(KeyCode::Char('z'), KeyModifiers::NONE);
        assert_eq!(app.audition_note, None);
        app.handle_key(KeyCode::Char('m'), KeyModifiers::NONE);
        assert_eq!(app.audition_note, Some(71));
        // A different key releases the previous note first.
        app.handle_key(KeyCode::Char('c'), KeyModifiers::NONE);
        assert_eq!(app.audition_note, Some(64));
    }

    #[test]
    fn section_jumps_e_and_t() {
        let mut app = offline_app();
        app.sel_field = 0;
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        assert_eq!(app.sel_field, 3); // Rate 1 · A
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        assert_eq!(app.sel_field, 7); // Level 1
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        assert_eq!(app.sel_field, 3);
        app.handle_key(KeyCode::Char('t'), KeyModifiers::NONE);
        assert_eq!(app.sel_field, 0); // Freq Coarse
    }

    #[test]
    fn bank_browser_filters_by_group_and_name() {
        let bank = factory_bank();
        // Group 0 = all; group 1 = piano.
        assert_eq!(bank_indices(&bank, 0, "").len(), 128);
        let piano = bank_indices(&bank, 1, "");
        assert_eq!(
            piano.len(),
            bank.iter().filter(|p| p.group == "piano").count()
        );
        // Name filter: case-insensitive substring, scoped by group.
        let scoped = bank_indices(&bank, 1, "grand");
        assert!(!scoped.is_empty());
        assert!(
            scoped
                .iter()
                .all(|&i| bank[i].group == "piano"
                    && bank[i].name.to_lowercase().contains("grand"))
        );
    }

    #[test]
    fn bank_prompt_opens_filters_and_loads() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('B'), KeyModifiers::SHIFT);
        assert!(matches!(app.prompt, Some(Prompt::Bank { .. })));
        // Typing filters the list and resets the cursor. (No 'r': it is the
        // audition key inside the browser.)
        for c in "piano".chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        match &app.prompt {
            Some(Prompt::Bank { filter, cursor, group_idx }) => {
                assert_eq!(filter, "piano");
                assert_eq!(*cursor, 0);
                assert_eq!(*group_idx, 0);
            }
            _ => panic!("bank prompt closed unexpectedly"),
        }
        // ←/→ switch groups.
        app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        match &app.prompt {
            Some(Prompt::Bank { group_idx, .. }) => assert_eq!(*group_idx, 1),
            _ => panic!("bank prompt closed unexpectedly"),
        }
        // Enter loads the highlighted instrument.
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.prompt.is_none());
        assert_eq!(app.patch.group, "piano");
    }

    #[test]
    fn rename_prompt_renames_the_patch() {
        let mut app = offline_app();
        app.patch.name = "OLD NAME".to_string();
        app.handle_key(KeyCode::Char('N'), KeyModifiers::SHIFT);
        assert!(matches!(app.prompt, Some(Prompt::Rename { .. })));
        // Clear the pre-filled name, then type a new one (dots allowed).
        for _ in 0..8 {
            app.handle_key(KeyCode::Backspace, KeyModifiers::NONE);
        }
        for c in "NEW.NAME".chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.prompt.is_none());
        assert_eq!(app.patch.name, "NEW.NAME");
        assert_eq!(app.message, "renamed NEW.NAME");
    }

    #[test]
    fn ui_renders_in_every_mode_without_panic() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let mut app = offline_app();
        app.refresh();
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        // Dashboard in operator mode.
        term.draw(|f| ui(&mut app, f)).unwrap();
        // LFO mode.
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        term.draw(|f| ui(&mut app, f)).unwrap();
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        // Bank browser: open, filter, draw.
        app.handle_key(KeyCode::Char('B'), KeyModifiers::SHIFT);
        term.draw(|f| ui(&mut app, f)).unwrap();
        for c in "piano".chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        term.draw(|f| ui(&mut app, f)).unwrap();
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        // Load picker (empty saved list), rename and save prompts.
        app.handle_key(KeyCode::Char('o'), KeyModifiers::NONE);
        term.draw(|f| ui(&mut app, f)).unwrap();
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('N'), KeyModifiers::SHIFT);
        term.draw(|f| ui(&mut app, f)).unwrap();
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        term.draw(|f| ui(&mut app, f)).unwrap();
    }
}
