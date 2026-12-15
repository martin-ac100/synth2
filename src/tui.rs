//! The ratatui TUI: a modern, dark-themed control surface for the synth
//! server (synth2-server).
//!
//! Layout: header strip (banner, patch, voices/events, device), an operator
//! bank with envelope sparklines, the algorithm matrix, a field editor, an
//! envelope graph, the LFO panel and a help footer. All editing is keyboard-
//! and mouse-driven and applies live to ringing notes; every command is an
//! HTTP call to the server — this process owns no audio or MIDI state.

use crossterm::event::{
    Event as CtEvent, KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Widget};
use ratatui::Frame;

use crate::client::Client;
use crate::edit::{field_get, field_set, lfo_get, lfo_set, sanitize_name, OP_FIELDS, LFO_FIELDS, LFO_WAVE_NAMES};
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
        "sine+32", "saw", "square", "pulse",
    ];
    NAMES[w.min(35) as usize]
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

/// Extra hint text for a field value (ratio, cents, wave name).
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
        _ => String::new(),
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
    let n_fields = if lfo_mode { LFO_FIELDS.len() } else { OP_FIELDS.len() };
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
    let lfo_rows: Vec<Rect> = (0..LFO_FIELDS.len())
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

/// A modal text prompt (save/load).
pub enum Prompt {
    /// Confirm saving the current patch under this file name.
    Save { file: String },
    /// Type a file name to load.
    Load { input: String },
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
    /// Selected operator field 0..14.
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
                    "LFO edit — arrows adjust".into()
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
            MouseEventKind::ScrollUp => {
                let step = if event.modifiers.contains(KeyModifiers::SHIFT) { 5 } else { 1 };
                let _ = (pos, &layout);
                self.adjust(step);
            }
            MouseEventKind::ScrollDown => {
                let step = if event.modifiers.contains(KeyModifiers::SHIFT) { 5 } else { 1 };
                self.adjust(-step);
            }
            _ => {}
        }
    }

    #[allow(dead_code)]
    fn in_edit_area(&self, pos: (i16, i16), layout: &UiLayout) -> bool {
        layout.edit.contains(ratatui::layout::Position::new(pos.0 as u16, pos.1 as u16))
    }

    fn mouse_select(&mut self, pos: (i16, i16), layout: &UiLayout) {
        let p = ratatui::layout::Position::new(pos.0 as u16, pos.1 as u16);
        if layout.edit.contains(p) {
            let count = if self.lfo_mode { LFO_FIELDS.len() } else { OP_FIELDS.len() };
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
                    self.sel_lfo = i.min(LFO_FIELDS.len() - 1);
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

    /// Number of fields in the current mode.
    fn field_count(&self) -> usize {
        if self.lfo_mode { LFO_FIELDS.len() } else { OP_FIELDS.len() }
    }

    /// Adjust the selected field by `delta` and apply live. The local patch
    /// is updated optimistically so the UI never lags behind the server.
    fn adjust(&mut self, delta: i32) {
        if self.lfo_mode {
            let (_, lo, hi) = LFO_FIELDS[self.sel_lfo.min(LFO_FIELDS.len() - 1)];
            let v = (lfo_get(&self.patch, self.sel_lfo) + delta).clamp(lo, hi);
            if v != lfo_get(&self.patch, self.sel_lfo) {
                lfo_set(&mut self.patch, self.sel_lfo, v);
                let _ = self.client.lfo(self.sel_lfo, v);
                self.message = format!("lfo {}", v);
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
        lines.push(Line::from(spans));
    }
    let block = panel("OPERATORS");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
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
    let mut hdr = vec![Span::styled("     ", Style::new())];
    for j in 0..6 {
        hdr.push(Span::styled(format!("{} ", j + 1), Style::new().fg(DIM)));
    }
    lines.push(Line::from(hdr));
    for i in 0..6 {
        let mut row = vec![Span::styled(format!("OP{} ", i + 1), Style::new().fg(TEXT))];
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

fn draw_editor(app: &App, f: &mut Frame, area: Rect, _rows: &[Rect]) {
    let title = if app.lfo_mode {
        "EDIT · LFO".to_string()
    } else {
        format!(
            "EDIT · OP{} {}",
            app.sel_op + 1,
            waveform_name_of(app.patch.operators[app.sel_op.min(5)].waveform)
        )
    };
    let fields = if app.lfo_mode { LFO_FIELDS.as_slice() } else { OP_FIELDS.as_slice() };
    let sel = if app.lfo_mode { app.sel_lfo } else { app.sel_field };
    let first = edit_scroll_first(area.height, sel, fields.len());
    let visible = area.height.saturating_sub(2) as usize;
    let last = (first + visible).min(fields.len());
    let mut lines: Vec<Line> = Vec::with_capacity(last - first);
    for i in first..last {
        let &(label, _, hi) = &fields[i];
        let val = if app.lfo_mode {
            lfo_get(&app.patch, i)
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
            Span::styled(format!("  {hint}"), style.fg(DIM)),
        ]));
    }
    let block = panel(&title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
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

fn draw_voice_lfo(app: &App, f: &mut Frame, area: Rect, _rows: &[Rect]) {
    let patch = &app.patch;
    let sel = app.sel_lfo;
    let first = edit_scroll_first(area.height, sel, LFO_FIELDS.len());
    let visible = area.height.saturating_sub(2) as usize;
    let last = (first + visible).min(LFO_FIELDS.len());
    let mut lines: Vec<Line> = Vec::with_capacity(last - first);
    for i in first..last {
        let (label, _, hi) = LFO_FIELDS[i];
        let val = lfo_get(patch, i);
        let selected = app.lfo_mode && app.sel_lfo == i;
        let style = if selected {
            Style::new().bg(SEL).fg(ACCENT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(TEXT)
        };
        let detail = match i {
            0 => format!("{:.1} Hz", crate::dx7::operator::lfo_speed_to_hz(val as u8)),
            4 => LFO_WAVE_NAMES[val.clamp(0, 5) as usize].to_string(),
            _ => String::new(),
        };
        lines.push(Line::from(vec![
            Span::styled(format!(" {:<9}", label), style),
            Span::styled(format!("{:>3}", val), Style::new().fg(ACCENT2).bg(if selected { SEL } else { PANEL })),
            Span::styled(format!(" {:>3}", hi), Style::new().fg(DIM).bg(if selected { SEL } else { PANEL })),
            Span::styled(format!("  {detail}"), style.fg(DIM)),
        ]));
    }
    let block = panel("VOICE / LFO");
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_footer(app: &App, f: &mut Frame, area: Rect) {
    let help = "1-6 op · Tab field · ←→ ±1 · ↑↓ ±5 · [ ] alg · f/F fb · l lfo · +/- vol · g/G group · ,. preset · s save · o load · r audition · q quit · mouse: click/scroll/drag";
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

fn draw_prompt(app: &App, f: &mut Frame, area: Rect) {
    let w = 56u16.min(area.width.saturating_sub(4));
    let h = 7u16;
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
        assert_eq!(waveform_name_of(35), "pulse");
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
    fn lfo_mode_cycles_five_fields() {
        let mut app = offline_app();
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        assert!(app.lfo_mode);
        app.sel_lfo = 4;
        app.handle_key(KeyCode::Tab, KeyModifiers::SHIFT);
        assert_eq!(app.sel_lfo, 3);
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.sel_lfo, 2); // wrapped 3->4->0->1->2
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
}
