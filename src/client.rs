//! Tiny blocking HTTP client for the Rust TUI (and other lightweight
//! clients) to talk to the synth server over 127.0.0.1.

use serde_json::Value;
use std::time::Duration;
use ureq::Agent;

/// A configured HTTP client for one synth server instance.
pub struct Client {
    agent: Agent,
    base: String,
}

impl Client {
    pub fn new(host: &str, port: u16) -> Self {
        let config = Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(250)))
            .build();
        let agent: Agent = config.into();
        Self {
            agent,
            base: format!("http://{host}:{port}"),
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// GET a JSON body. Returns `None` if the server is unreachable or the
    /// request fails — callers treat offline as "keep last state".
    pub fn get(&self, path: &str) -> Option<Value> {
        let mut res = self.agent.get(format!("{}{}", self.base, path)).call().ok()?;
        res.body_mut().read_json::<Value>().ok()
    }

    /// POST a JSON body, returning the JSON response.
    pub fn post(&self, path: &str, body: &Value) -> Option<Value> {
        let mut res = self
            .agent
            .post(format!("{}{}", self.base, path))
            .send_json(body)
            .ok()?;
        res.body_mut().read_json::<Value>().ok()
    }

    /// GET /api/state — full snapshot (patch, voices, events, device, …).
    pub fn state(&self) -> Option<Value> {
        self.get("/api/state")
    }

    /// GET /api/status — small status payload.
    pub fn status(&self) -> Option<Value> {
        self.get("/api/status")
    }

    /// GET /api/bank — the full instrument bank with complete patches
    /// (cached once by the TUI for optimistic local preset loading).
    pub fn bank(&self) -> Option<Value> {
        self.get("/api/bank")
    }

    /// Apply a partial patch (any of name/algorithm/feedback/volume/lfo.*,
    /// reverb_*/chorus_mix/osc_key_sync, peg_rates/peg_levels).
    pub fn patch(&self, body: &Value) -> Option<Value> {
        self.post("/api/patch", body)
    }

    /// Set one operator field. `field` is a numeric index or a name.
    pub fn operator(&self, op: usize, field: usize, value: i32) -> Option<Value> {
        self.post(
            "/api/operator",
            &serde_json::json!({ "op": op, "field": field, "value": value }),
        )
    }

    /// Set one LFO field.
    pub fn lfo(&self, field: usize, value: i32) -> Option<Value> {
        self.post("/api/lfo", &serde_json::json!({ "field": field, "value": value }))
    }

    /// Load a built-in preset by index.
    pub fn preset(&self, index: usize) -> Option<Value> {
        self.post("/api/preset", &serde_json::json!({ "index": index }))
    }

    /// Note on/off (default on, velocity 100).
    pub fn note(&self, note: u8, velocity: u8, on: bool) -> Option<Value> {
        self.post(
            "/api/note",
            &serde_json::json!({ "note": note, "velocity": velocity, "on": on }),
        )
    }

    /// Play the 250ms audition note.
    pub fn audition(&self) -> Option<Value> {
        self.post("/api/audition", &Value::Null)
    }

    /// Release all notes.
    pub fn all_notes_off(&self) -> Option<Value> {
        self.post("/api/all-notes-off", &Value::Null)
    }

    /// Save the current patch as `patches/<name>.json`.
    pub fn save(&self, name: &str) -> Option<Value> {
        self.post("/api/save", &serde_json::json!({ "name": name }))
    }

    /// Load a patch from `patches/<name>.json`.
    pub fn load(&self, name: &str) -> Option<Value> {
        self.post("/api/load", &serde_json::json!({ "name": name }))
    }

    /// GET /api/patches — saved patch names (stems of `patches/*.json`),
    /// sorted alphabetically; empty when the server has none saved yet.
    pub fn patches(&self) -> Vec<String> {
        self.get("/api/patches")
            .and_then(|v| v.get("patches").cloned())
            .and_then(|p| serde_json::from_value(p).ok())
            .unwrap_or_default()
    }

    /// POST /api/sustain — latch or unlatch the sustain pedal (CC 64).
    pub fn sustain(&self, down: bool) -> Option<Value> {
        self.post("/api/sustain", &serde_json::json!({ "down": down }))
    }

    /// POST /api/mod-wheel — mod wheel (CC 1), normalized 0.0..=1.0.
    pub fn mod_wheel(&self, value: f32) -> Option<Value> {
        self.post("/api/mod-wheel", &serde_json::json!({ "value": value }))
    }

    /// POST /api/bend — global pitch bend in semitones (±2 = full deflection).
    pub fn bend(&self, semitones: f32) -> Option<Value> {
        self.post("/api/bend", &serde_json::json!({ "semitones": semitones }))
    }
}
