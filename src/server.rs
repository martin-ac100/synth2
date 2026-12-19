//! synth2-server: the audio/MIDI/synthesis backend.
//!
//! Owns the engine, MIDI input and the PipeWire/ALSA audio stream, and
//! serves the GUI and a JSON API over HTTP so the Rust TUI (and any other
//! client) can drive the synth over `127.0.0.1`.
//!
//! No frontend code lives here: the GUI assets are embedded strings served
//! at classic paths, and all state mutations go through JSON POSTs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::dx7::patch::Patch;
use crate::edit::{field_set, lfo_set, sanitize_name};
use crate::engine::Engine;
use crate::midi::{connect_hardware, create_virtual_port, MidiStatus};

/// The HTML/CSS/JS frontend for the GUI. Embedded at compile time so the
/// binary is self-contained.
const INDEX_HTML: &str = include_str!("../web/index.html");
const INDEX_CSS: &str = include_str!("../web/style.css");
const INDEX_JS: &str = include_str!("../web/app.js");

// ---------------------------------------------------------------- state ---

/// Shared server state. The engine is wrapped in a mutex; axum handlers
/// lock it briefly and never hold it across an `.await`.
pub struct AppState {
    pub engine: Arc<Mutex<Engine>>,
    pub midi: Arc<Mutex<MidiStatus>>,
    pub device: String,
    /// Directory where user-saved patches live.
    pub patches_dir: PathBuf,
    /// Preset index of the currently loaded patch (by name), if any.
    /// Shared with the MIDI handlers so hardware ProgramChanges keep the
    /// GUI/TUI selector in sync.
    pub preset_index: Arc<Mutex<Option<usize>>>,
    /// The active instrument bank: loaded from disk at startup (one JSON
    /// file per instrument) or the embedded factory bank. Program changes
    /// and the GUI/TUI selectors index into it.
    pub bank: Arc<Vec<Patch>>,
    /// Audition generation counter: supersedes stale audition timers.
    pub audition_gen: AtomicU64,
    /// Audio-stream diagnostics: periods silenced by engine-lock contention
    /// and host-reported xruns (both monotonic counters).
    pub audio_contentions: Option<Arc<AtomicU64>>,
    pub audio_xruns: Option<Arc<AtomicU64>>,
}

impl AppState {
    pub fn new(
        engine: Arc<Mutex<Engine>>,
        midi: Arc<Mutex<MidiStatus>>,
        device: String,
        preset_index: Arc<Mutex<Option<usize>>>,
        bank: Arc<Vec<Patch>>,
    ) -> Self {
        Self {
            engine,
            midi,
            device,
            patches_dir: PathBuf::from("patches"),
            preset_index,
            bank,
            audition_gen: AtomicU64::new(0),
            audio_contentions: None,
            audio_xruns: None,
        }
    }

    /// Snapshot of the full state, used by `GET /api/state`.
    pub fn state_json(&self) -> Value {
        let eng = self.engine.lock().unwrap();
        let patch = eng.current_patch();
        let voices = eng.active_voices();
        drop(eng);
        let midi = self.midi.lock().unwrap().clone();
        let preset_index = self.preset_index.lock().unwrap().unwrap_or(usize::MAX);
        json!({
            "patch": patch,
            "voices": voices,
            "events": midi.events,
            "last_event": midi.last,
            "last_at": midi.last_at,
            "device": self.device,
            "ports": midi.ports.len(),
            "groups": crate::dx7::GROUPS,
            "presets": presets_json(&self.bank),
            "preset_index": if preset_index == usize::MAX { Value::Null } else { json!(preset_index) },
        })
    }

    fn set_preset_index(&self, index: Option<usize>) {
        *self.preset_index.lock().unwrap() = index;
    }
}

// ------------------------------------------------------------- handlers ---

/// GET / — serve the DX7-style GUI.
async fn index() -> impl IntoResponse {
    Html(INDEX_HTML)
}

async fn style() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        INDEX_CSS,
    )
}

async fn app_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        INDEX_JS,
    )
}

/// GET /api/state — full state snapshot (patch, voice count, events, etc.).
async fn api_state(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.state_json())
}

/// GET /api/status — small status-only payload for lightweight clients.
async fn api_status(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let eng = state.engine.lock().unwrap();
    let voices = eng.active_voices();
    let held = eng.held_voices();
    let patch = eng.current_patch();
    let sustain = eng.sustain_down();
    drop(eng);
    let midi = state.midi.lock().unwrap().clone();
    let preset_index = state.preset_index.lock().unwrap().unwrap_or(usize::MAX);
    Json(json!({
        "voices": voices,
        "held": held,
        "events": midi.events,
        "last_event": midi.last,
        "events_active": midi.last_at,
        "patch_name": patch.name,
        "algorithm": patch.algorithm,
        "feedback": patch.feedback,
        "volume": patch.volume,
        "reverb_mix": patch.reverb_mix,
        "reverb_decay": patch.reverb_decay,
        "reverb_damp": patch.reverb_damp,
        "lfo_speed": patch.lfo_speed,
        "lfo_delay": patch.lfo_delay,
        "lfo_amd": patch.lfo_amd,
        "lfo_pmd": patch.lfo_pmd,
        "lfo_wave": patch.lfo_wave,
        "device": state.device,
        "ports": midi.ports.len(),
        "preset_index": if preset_index == usize::MAX { Value::Null } else { json!(preset_index) },
        "contentions": state.audio_contentions.as_ref().map(|c| c.load(Ordering::Relaxed)).unwrap_or(0),
        "xruns": state.audio_xruns.as_ref().map(|x| x.load(Ordering::Relaxed)).unwrap_or(0),
        "sustain": sustain,
    }))
}

/// POST /api/patch — apply a partial patch. Fields absent from the body are
/// left unchanged. Applied to the CURRENT patch (which is also what the GUI
/// polls).
#[derive(Deserialize, Default)]
struct PatchPatchRequest {
    name: Option<String>,
    algorithm: Option<u8>,
    feedback: Option<u8>,
    lfo_speed: Option<u8>,
    lfo_delay: Option<u8>,
    lfo_amd: Option<u8>,
    lfo_pmd: Option<u8>,
    lfo_wave: Option<u8>,
    volume: Option<u8>,
    reverb_mix: Option<u8>,
    reverb_decay: Option<u8>,
    reverb_damp: Option<u8>,
    chorus_mix: Option<u8>,
    osc_key_sync: Option<bool>,
    peg_rates: Option<[u8; 4]>,
    peg_levels: Option<[u8; 4]>,
}

async fn api_patch(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PatchPatchRequest>,
) -> impl IntoResponse {
    let mut eng = state.engine.lock().unwrap();
    let mut patch = eng.current_patch();
    if let Some(v) = body.name {
        patch.name = v;
    }
    if let Some(v) = body.algorithm {
        patch.algorithm = v;
    }
    if let Some(v) = body.feedback {
        patch.feedback = v;
    }
    if let Some(v) = body.lfo_speed {
        patch.lfo_speed = v;
    }
    if let Some(v) = body.lfo_delay {
        patch.lfo_delay = v;
    }
    if let Some(v) = body.lfo_amd {
        patch.lfo_amd = v;
    }
    if let Some(v) = body.lfo_pmd {
        patch.lfo_pmd = v;
    }
    if let Some(v) = body.lfo_wave {
        patch.lfo_wave = v;
    }
    if let Some(v) = body.volume {
        patch.volume = v;
    }
    if let Some(v) = body.reverb_mix {
        patch.reverb_mix = v;
    }
    if let Some(v) = body.reverb_decay {
        patch.reverb_decay = v;
    }
    if let Some(v) = body.reverb_damp {
        patch.reverb_damp = v;
    }
    if let Some(v) = body.chorus_mix {
        patch.chorus_mix = v;
    }
    if let Some(v) = body.osc_key_sync {
        patch.osc_key_sync = v;
    }
    if let Some(v) = body.peg_rates {
        patch.peg_rates = v;
    }
    if let Some(v) = body.peg_levels {
        patch.peg_levels = v;
    }
    patch.sanitize();
    eng.apply_patch(patch.clone());
    drop(eng);
    state.set_preset_index(None);
    Json(json!({ "ok": true, "patch": patch }))
}

/// POST /api/operator — set one operator field. `field` accepts either the
/// numeric index (0..=21) or a name ("freq_coarse", "level2", "kls_bp",
/// "output_level", "fixed_freq_hz", ...).
#[derive(Deserialize)]
struct OperatorEditRequest {
    op: usize,
    #[serde(rename = "field")]
    field: Option<Value>,
    #[serde(rename = "field_i")]
    field_idx: Option<usize>,
    value: i32,
}

fn operator_field_index(field: &Value) -> Option<usize> {
    match field {
        Value::Number(n) => n.as_u64().map(|v| v as usize),
        Value::String(s) => match s.as_str() {
            "freq_coarse" => Some(0),
            "freq_fine" => Some(1),
            "detune" => Some(2),
            "rate1" | "rate_a" => Some(3),
            "rate2" | "rate_d" => Some(4),
            "rate3" | "rate_s" => Some(5),
            "rate4" | "rate_r" => Some(6),
            "level1" => Some(7),
            "level2" => Some(8),
            "level3" => Some(9),
            "level4" => Some(10),
            "velocity" => Some(11),
            "ams" => Some(12),
            "waveform" => Some(13),
            "rate_scaling" | "krs" => Some(14),
            "kls_breakpoint" | "kls_bp" => Some(15),
            "kls_left_depth" | "kls_ld" => Some(16),
            "kls_right_depth" | "kls_rd" => Some(17),
            "kls_left_curve" | "kls_lc" => Some(18),
            "kls_right_curve" | "kls_rc" => Some(19),
            "output_level" | "out" => Some(20),
            "fixed_freq_hz" | "fixed_freq" => Some(21),
            _ => None,
        },
        _ => None,
    }
}

async fn api_operator(
    State(state): State<Arc<AppState>>,
    Json(body): Json<OperatorEditRequest>,
) -> Response {
    let field = body.field.and_then(|f| operator_field_index(&f)).or(body.field_idx);
    let Some(field) = field else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": format!("field: unknown (numeric 0..={} or name)", crate::edit::OP_FIELDS.len() - 1) }))).into_response();
    };
    if field >= crate::edit::OP_FIELDS.len() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": format!("field: must be 0..={}", crate::edit::OP_FIELDS.len() - 1) }))).into_response();
    }
    if body.op >= crate::dx7::patch::NUM_OPS {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "op: must be 0..=5" }))).into_response();
    }
    let mut eng = state.engine.lock().unwrap();
    let mut patch = eng.current_patch();
    {
        let op = &mut patch.operators[body.op];
        field_set(op, field, body.value);
    }
    patch.sanitize();
    eng.apply_patch(patch.clone());
    drop(eng);
    state.set_preset_index(None);
    Json(json!({ "ok": true, "patch": patch })).into_response()
}

/// POST /api/lfo — set one LFO field.
#[derive(Deserialize)]
struct LfoEditRequest {
    #[serde(rename = "field")]
    field: Option<Value>,
    #[serde(rename = "field_i")]
    field_idx: Option<usize>,
    value: i32,
}

fn lfo_field_index(field: &Value) -> Option<usize> {
    match field {
        Value::Number(n) => n.as_u64().map(|v| v as usize),
        Value::String(s) => match s.as_str() {
            "speed" | "lfo_speed" => Some(0),
            "delay" | "lfo_delay" => Some(1),
            "amd" | "lfo_amd" => Some(2),
            "pmd" | "lfo_pmd" => Some(3),
            "wave" | "lfo_wave" => Some(4),
            _ => None,
        },
        _ => None,
    }
}

async fn api_lfo(
    State(state): State<Arc<AppState>>,
    Json(body): Json<LfoEditRequest>,
) -> Response {
    let field = body.field.and_then(|f| lfo_field_index(&f)).or(body.field_idx);
    let Some(field) = field else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "field: unknown (numeric 0..=4 or name)" }))).into_response();
    };
    if field >= crate::edit::LFO_FIELDS.len() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "field: must be 0..=4" }))).into_response();
    }
    let mut eng = state.engine.lock().unwrap();
    let mut patch = eng.current_patch();
    lfo_set(&mut patch, field, body.value);
    patch.sanitize();
    eng.apply_patch(patch.clone());
    drop(eng);
    state.set_preset_index(None);
    Json(json!({ "ok": true, "patch": patch })).into_response()
}

/// POST /api/preset — load a built-in preset by index.
#[derive(Deserialize)]
struct PresetRequest {
    index: usize,
}

async fn api_preset(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PresetRequest>,
) -> Response {
    let Some(preset) = state.bank.get(body.index) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "unknown preset index" }))).into_response();
    };
    let preset = preset.clone();
    let mut eng = state.engine.lock().unwrap();
    eng.apply_patch(preset.clone());
    drop(eng);
    state.set_preset_index(Some(body.index));
    Json(json!({ "ok": true, "patch": preset })).into_response()
}

/// POST /api/note — note on/off. `on` defaults to true.
#[derive(Deserialize)]
struct NoteRequest {
    note: u8,
    velocity: Option<u8>,
    on: Option<bool>,
}

async fn api_note(
    State(state): State<Arc<AppState>>,
    Json(body): Json<NoteRequest>,
) -> impl IntoResponse {
    let mut eng = state.engine.lock().unwrap();
    if body.on.unwrap_or(true) {
        eng.note_on(body.note, body.velocity.unwrap_or(100));
    } else {
        eng.note_off(body.note);
    }
    drop(eng);
    Json(json!({ "ok": true }))
}

/// POST /api/audition — play a 250ms audition note (C4, vel 100).
async fn api_audition(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let engine = state.engine.clone();
    // Generation counter: a later audition supersedes an earlier one, so the
    // stale timer's note-off cannot cut the new note short.
    let gen_id = state.audition_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let state = state.clone();
    tokio::spawn(async move {
        {
            let mut eng = engine.lock().unwrap();
            eng.note_on(60, 100);
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        if state.audition_gen.load(Ordering::SeqCst) == gen_id {
            let mut eng = engine.lock().unwrap();
            eng.note_off(60);
        }
    });
    Json(json!({ "ok": true }))
}

/// POST /api/all-notes-off
async fn api_all_notes_off(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut eng = state.engine.lock().unwrap();
    eng.all_notes_off();
    drop(eng);
    Json(json!({ "ok": true }))
}

/// POST /api/save — persist the current patch to `patches/<name>.json`.
#[derive(Deserialize)]
struct NameRequest {
    name: Option<String>,
}

async fn api_save(
    State(state): State<Arc<AppState>>,
    Json(body): Json<NameRequest>,
) -> impl IntoResponse {
    let name = body.name.unwrap_or_default();
    let name = if name.trim().is_empty() {
        state.engine.lock().unwrap().current_patch().name
    } else {
        name
    };
    let file = sanitize_name(&name);
    let patch = state.engine.lock().unwrap().current_patch();
    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(&state.patches_dir).map_err(|e| e.to_string())?;
        let path = state.patches_dir.join(format!("{file}.json"));
        let json = serde_json::to_string_pretty(&patch).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => Json(json!({ "ok": true, "file": format!("patches/{file}.json") })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

/// POST /api/load — load a patch from `patches/<name>.json`.
async fn api_load(
    State(state): State<Arc<AppState>>,
    Json(body): Json<NameRequest>,
) -> impl IntoResponse {
    let name = body.name.unwrap_or_default();
    if name.trim().is_empty() {
        return Json(json!({ "ok": false, "error": "name required" }));
    }
    let file = sanitize_name(&name);
    let path = state.patches_dir.join(format!("{file}.json"));
    let result = (|| -> Result<Patch, String> {
        let json = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut p: Patch = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        p.sanitize();
        Ok(p)
    })();
    match result {
        Ok(p) => {
            let name = p.name.clone();
            let mut eng = state.engine.lock().unwrap();
            eng.apply_patch(p.clone());
            drop(eng);
            state.set_preset_index(None);
            Json(json!({ "ok": true, "name": name, "patch": p }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

/// GET /api/patches — list the user-saved patch names in `patches/`, sorted
/// alphabetically. The stems are the file names without `.json`; the list is
/// empty when the directory does not exist yet (nothing saved so far).
async fn api_patches(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut patches: Vec<String> = match std::fs::read_dir(&state.patches_dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let path = e.path();
                if path.extension().and_then(|x| x.to_str()) == Some("json") {
                    path.file_stem().and_then(|s| s.to_str()).map(|s| s.to_string())
                } else {
                    None
                }
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    patches.sort();
    Json(json!({ "ok": true, "patches": patches }))
}

/// POST /api/sustain — latch or unlatch the sustain pedal (CC 64).
#[derive(Deserialize)]
struct SustainRequest {
    down: bool,
}

async fn api_sustain(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SustainRequest>,
) -> impl IntoResponse {
    let mut eng = state.engine.lock().unwrap();
    eng.set_sustain(body.down);
    drop(eng);
    Json(json!({ "ok": true, "sustain": body.down }))
}

/// POST /api/mod-wheel — set the mod wheel (CC 1), normalized 0.0..=1.0.
#[derive(Deserialize)]
struct ModWheelRequest {
    value: f32,
}

async fn api_mod_wheel(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ModWheelRequest>,
) -> impl IntoResponse {
    let mut eng = state.engine.lock().unwrap();
    eng.set_mod_wheel(body.value);
    drop(eng);
    Json(json!({ "ok": true, "value": body.value.clamp(0.0, 1.0) }))
}

/// POST /api/bend — global pitch bend in semitones (±2 = full MIDI deflection).
#[derive(Deserialize)]
struct BendRequest {
    semitones: f32,
}

async fn api_bend(
    State(state): State<Arc<AppState>>,
    Json(body): Json<BendRequest>,
) -> impl IntoResponse {
    let mut eng = state.engine.lock().unwrap();
    eng.set_bend(body.semitones);
    drop(eng);
    Json(json!({ "ok": true, "semitones": body.semitones }))
}

/// The whole state as a single JSON payload is also useful to the TUI; keep
/// `AppState::state_json` as the single source of truth for `/api/state`.

/// Build the axum router for the server.
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/style.css", get(style))
        .route("/app.js", get(app_js))
        .route("/api/state", get(api_state))
        .route("/api/status", get(api_status))
        .route("/api/patch", post(api_patch))
        .route("/api/operator", post(api_operator))
        .route("/api/lfo", post(api_lfo))
        .route("/api/preset", post(api_preset))
        .route("/api/note", post(api_note))
        .route("/api/audition", post(api_audition))
        .route("/api/all-notes-off", post(api_all_notes_off))
        .route("/api/save", post(api_save))
        .route("/api/load", post(api_load))
        .route("/api/patches", get(api_patches))
        .route("/api/sustain", post(api_sustain))
        .route("/api/mod-wheel", post(api_mod_wheel))
        .route("/api/bend", post(api_bend))
        .route("/api/presets", get(api_presets))
        .route("/api/bank", get(api_bank))
        .with_state(state)
}

async fn api_presets(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(presets_json(&state.bank))
}

/// GET /api/bank — the full instrument bank with complete patches, so the
/// TUI can cache it once for optimistic local preset loading.
async fn api_bank(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(
        state
            .bank
            .iter()
            .enumerate()
            .map(|(i, p)| {
                json!({ "index": i, "name": p.name, "group": p.group, "patch": p })
            })
            .collect::<Vec<_>>(),
    )
}

/// Build the store for the server: engine + MIDI connections + audio device.
pub struct RunningServer {
    pub state: Arc<AppState>,
    _midi_conns: Vec<crate::midi::MidiInputConnection<crate::midi::MidiHandler>>,
    _audio: Option<crate::audio::AudioOut>,
}

pub fn start(
    patch: Patch,
    buffer_frames: u32,
    bank: Vec<Patch>,
) -> (RunningServer, Vec<String>) {
    let engine = Arc::new(Mutex::new(Engine::new(patch)));
    let midi_status = Arc::new(Mutex::new(MidiStatus::default()));
    // Shared preset slot: written by the MIDI handlers on ProgramChange,
    // owned by AppState for the GUI/TUI selector.
    let preset_index = Arc::new(Mutex::new(None));
    // Instrument bank: immutable after startup; MIDI program changes and
    // the GUI/TUI selectors index into the same list.
    let bank = Arc::new(bank);

    let audio = match crate::audio::start(engine.clone(), buffer_frames) {
        Ok(a) => {
            println!(
                "synth2-server: audio: {} @ {} Hz, buffer {} frames ({:.1} ms latency)",
                a.device_name,
                a.sample_rate,
                a.buffer_frames,
                a.latency_ms()
            );
            Some(a)
        }
        Err(e) => {
            eprintln!("synth2-server: audio unavailable ({e}) — running silent");
            None
        }
    };
    let device = audio
        .as_ref()
        .map(|a| format!("{} @ {}Hz", a.device_name, a.sample_rate))
        .unwrap_or_else(|| "no audio".into());

    let (mut conns, failed) = connect_hardware(
        engine.clone(),
        midi_status.clone(),
        bank.clone(),
        preset_index.clone(),
    );
    for f in &failed {
        eprintln!("synth2-server: midi: {f}");
    }
    if conns.is_empty() {
        #[cfg(unix)]
        match create_virtual_port(
            engine.clone(),
            midi_status.clone(),
            bank.clone(),
            preset_index.clone(),
            "synth2",
        ) {
            Ok(c) => {
                conns.push(c);
                println!("synth2-server: no MIDI inputs found — created virtual port 'synth2'");
            }
            Err(e) => eprintln!("synth2-server: virtual MIDI port failed: {e}"),
        }
        #[cfg(not(unix))]
        eprintln!("synth2-server: no MIDI input ports found");
    } else {
        println!("synth2-server: midi: {} input port(s)", conns.len());
    }

    let mut state = AppState::new(engine, midi_status, device, preset_index, bank);
    if let Some(a) = audio.as_ref() {
        state.audio_contentions = Some(a.contentions.clone());
        state.audio_xruns = Some(a.xruns.clone());
    }
    let state = Arc::new(state);
    // Show the matching bank instrument on the GUI when the boot patch is one.
    let boot_name = state.engine.lock().unwrap().current_patch().name.clone();
    if let Some(i) = state.bank.iter().position(|p| p.name == boot_name) {
        state.set_preset_index(Some(i));
    }
    let failed = failed;
    (
        RunningServer {
            state: state.clone(),
            _midi_conns: conns,
            _audio: audio,
        },
        failed,
    )
}

/// Serialize a bank for `/api/presets` / `/api/state` (kept as a helper for
/// tests): index, name and instrument group of every entry.
pub fn presets_json(bank: &[Patch]) -> Vec<Value> {
    bank
        .iter()
        .enumerate()
        .map(|(i, p)| json!({ "index": i, "name": p.name, "group": p.group }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dx7::PRESETS;

    /// Minimal server state: engine with the first legacy preset, the full
    /// factory bank, no MIDI ports. Audio is never started in tests.
    fn test_state(patches_dir: PathBuf) -> Arc<AppState> {
        let engine = Arc::new(Mutex::new(Engine::new(PRESETS[0].clone())));
        let midi = Arc::new(Mutex::new(MidiStatus::default()));
        let preset_index = Arc::new(Mutex::new(None));
        let bank = Arc::new(crate::dx7::factory_bank());
        let mut state = AppState::new(engine, midi, "test".into(), preset_index, bank);
        state.patches_dir = patches_dir;
        Arc::new(state)
    }

    async fn body_json(resp: Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn api_patches_lists_saved_patch_stems_sorted() {
        let missing = std::env::temp_dir().join("synth2_patches_missing_test");
        std::fs::remove_dir_all(&missing).ok();
        let state = test_state(missing.clone());
        // Missing directory: empty list, not an error.
        let resp = api_patches(State(state.clone())).await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let v = body_json(resp).await;
        assert_eq!(v["patches"].as_array().unwrap().len(), 0);

        // Populate the directory: only *.json stems, sorted, non-json ignored.
        let dir = std::env::temp_dir().join(format!("synth2_patches_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("MY_LEAD.json"), "{}").unwrap();
        std::fs::write(dir.join("BASS_1.json"), "{}").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let state = test_state(dir.clone());
        let resp = api_patches(State(state.clone())).await.into_response();
        let v = body_json(resp).await;
        assert_eq!(v["ok"], json!(true));
        assert_eq!(v["patches"], json!(["BASS_1", "MY_LEAD"]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn performance_control_endpoints_drive_the_engine() {
        let state = test_state(std::env::temp_dir().join("synth2_perf_unused"));

        // Sustain latches and unlatches.
        let resp = api_sustain(State(state.clone()), Json(SustainRequest { down: true }))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(state.engine.lock().unwrap().sustain_down());
        let resp = api_sustain(State(state.clone()), Json(SustainRequest { down: false }))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(!state.engine.lock().unwrap().sustain_down());

        // Mod wheel: out-of-range values clamp into 0.0..=1.0.
        let resp = api_mod_wheel(State(state.clone()), Json(ModWheelRequest { value: 0.5 }))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let v = body_json(resp).await;
        assert_eq!(v["value"], json!(0.5));
        let resp = api_mod_wheel(State(state.clone()), Json(ModWheelRequest { value: 3.0 }))
            .await
            .into_response();
        let v = body_json(resp).await;
        assert_eq!(v["value"], json!(1.0));

        // Bend accepts any semitone range.
        let resp = api_bend(State(state.clone()), Json(BendRequest { semitones: 1.5 }))
            .await
            .into_response();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[test]
    fn state_json_exposes_groups_and_preset_groups() {
        let state = test_state(std::env::temp_dir().join("synth2_state_unused"));
        let v = state.state_json();
        assert_eq!(v["groups"], json!(crate::dx7::GROUPS));
        let presets = v["presets"].as_array().unwrap();
        assert_eq!(presets.len(), 128);
        for p in presets {
            assert!(p["group"].is_string(), "preset {} lacks a group", p["name"]);
        }
    }

    #[test]
    fn operator_field_index_covers_the_new_fields() {
        // Numeric indices pass through; the new fields answer to both their
        // full names and their short aliases.
        assert_eq!(operator_field_index(&json!(0)), Some(0));
        assert_eq!(operator_field_index(&json!(21)), Some(21));
        assert_eq!(operator_field_index(&json!("output_level")), Some(20));
        assert_eq!(operator_field_index(&json!("out")), Some(20));
        assert_eq!(operator_field_index(&json!("fixed_freq_hz")), Some(21));
        assert_eq!(operator_field_index(&json!("fixed_freq")), Some(21));
        assert_eq!(operator_field_index(&json!("nonsense")), None);
        assert_eq!(operator_field_index(&json!(true)), None);
    }

    #[tokio::test]
    async fn api_operator_sets_output_level_and_fixed_freq() {
        let state = test_state(std::env::temp_dir().join("synth2_op_unused"));
        // Output level by name.
        let req = OperatorEditRequest {
            op: 0,
            field: Some(json!("output_level")),
            field_idx: None,
            value: 76,
        };
        let resp = api_operator(State(state.clone()), Json(req)).await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let v = body_json(resp).await;
        assert_eq!(v["patch"]["operators"][0]["output_level"], json!(76));
        // Fixed frequency by numeric index, then verified through sanitize().
        let req = OperatorEditRequest {
            op: 2,
            field: None,
            field_idx: Some(21),
            value: 110,
        };
        let resp = api_operator(State(state.clone()), Json(req)).await.into_response();
        let v = body_json(resp).await;
        assert_eq!(v["patch"]["operators"][2]["fixed_freq_hz"], json!(110.0));
        // Out-of-range field index is rejected, not silently clamped.
        let req = OperatorEditRequest {
            op: 0,
            field: None,
            field_idx: Some(crate::edit::OP_FIELDS.len()),
            value: 1,
        };
        let resp = api_operator(State(state.clone()), Json(req)).await.into_response();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn api_patch_accepts_fx_sync_and_peg_fields() {
        let state = test_state(std::env::temp_dir().join("synth2_patch_unused"));
        let req = PatchPatchRequest {
            chorus_mix: Some(30),
            osc_key_sync: Some(false),
            peg_rates: Some([96, 78, 99, 99]),
            peg_levels: Some([51, 50, 50, 50]),
            reverb_damp: Some(60),
            ..Default::default()
        };
        let resp = api_patch(State(state.clone()), Json(req)).await.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        let v = body_json(resp).await;
        let p = &v["patch"];
        assert_eq!(p["chorus_mix"], json!(30));
        assert_eq!(p["osc_key_sync"], json!(false));
        assert_eq!(p["reverb_damp"], json!(60));
        assert_eq!(p["peg_rates"], json!([96, 78, 99, 99]));
        assert_eq!(p["peg_levels"], json!([51, 50, 50, 50]));
        // The engine sees the same values on the shared patch.
        let eng = state.engine.lock().unwrap();
        let cur = eng.current_patch();
        assert_eq!(cur.chorus_mix, 30);
        assert!(!cur.osc_key_sync);
        assert_eq!(cur.peg_rates, [96, 78, 99, 99]);
        assert_eq!(cur.peg_levels, [51, 50, 50, 50]);
    }
}
