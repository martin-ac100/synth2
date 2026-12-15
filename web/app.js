/* SYNTH2 GUI — a DX7-inspired control surface for the synth server.
 *
 * The browser is a pure client: it polls GET /api/state every 250 ms for the
 * patch + telemetry and sends JSON POSTs for every edit, preset, note or
 * transport action. Everything is keyboard- and pointer-friendly.
 */
"use strict";

/* ── constants ───────────────────────────────────────────────────────── */
const OP_FIELDS = [
  ["Freq Coarse", 0, 31], ["Freq Fine", 0, 99], ["Detune", -7, 7],
  ["Rate 1 · A", 0, 99], ["Rate 2 · D", 0, 99], ["Rate 3 · S", 0, 99], ["Rate 4 · R", 0, 99],
  ["Level 1", 0, 99], ["Level 2", 0, 99], ["Level 3", 0, 99], ["Level 4", 0, 99],
  ["Velocity", 0, 7], ["Ams · LFO", 0, 3], ["Waveform", 0, 32],
];
const LFO_FIELDS = [
  ["Speed", 0, 99], ["Delay", 0, 99], ["Amd", 0, 99], ["Pmd", 0, 99], ["Wave", 0, 5],
];
const LFO_WAVE_NAMES = ["tri", "saw↓", "saw↑", "sqr", "sine", "S&H"];
const WAVE_NAMES = [
  "saw↓", "sine", "saw↑", "sqr", "saw", "tri", "tri↓", "sq↓",
  "tri up", "sine²", "sine³", "sine⁴", "sine⁵", "sine⁶", "sine⁷", "sine⁸",
  "sine⁹", "sine¹⁰", "sine¹¹", "sine¹²", "sine¹³", "sine¹⁴", "sine¹⁵", "sine¹⁶",
  "sine¹⁷", "sine¹⁸", "sine¹⁹", "sine²⁰", "sine²¹", "sine²²", "sine²³", "sine²⁴", "sine²⁵",
];
/* The 32 DX7 algorithms: bit i (0-based) = operator i+1 is a carrier.
 * Also the feedback source operator per algorithm (0-based index).
 * Values mirror src/dx7/algorithm.rs (authoritative). */
const ALG_CARRIERS = [
  5, 5, 9, 9, 21, 21, 5, 5,
  5, 9, 9, 5, 5, 5, 5, 1,
  1, 1, 25, 11, 27, 29, 27, 31,
  31, 11, 11, 37, 23, 39, 31, 63,
];
const ALG_FB_SRC = [
  5, 1, 5, 3, 5, 4, 5, 3,
  1, 2, 5, 1, 5, 5, 1, 5,
  1, 2, 5, 2, 2, 5, 5, 5,
  5, 5, 2, 4, 5, 4, 5, 5,
];

const NOTE_NAMES = ["C","C#","D","D#","E","F","F#","G","G#","A","A#","B"];
const WHITE_PC = [0, 2, 4, 5, 7, 9, 11];   // C D E F G A B
const BLACK_PC = [1, 3, 6, 8, 10];           // C# D# F# G# A#

/* Instrument groups (mirrors src/dx7/bank.rs GROUPS — authoritative). */
const GROUPS = ["piano", "e.piano", "organ", "strings", "synth"];

/* ── state ───────────────────────────────────────────────────────────── */
const state = {
  last: null,
  selOp: 0,
  selField: 0,
  lfoMode: false,
  selLfo: 0,
  pressedKeys: new Set(),
  hoverOp: -1,
  /* Group filter for preset browsing: null = all groups, else a GROUPS name. */
  group: null,
  /* Cache key for the preset dropdown so it only rebuilds when the bank
   * (or its filter) actually changes — keeps the <select> stable while the
   * user interacts with it. */
  presetsKey: "",
};

/* ── helpers ────────────────────────────────────────────────────────── */
function $(id) { return document.getElementById(id); }

async function api(path, body) {
  const res = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body ?? {}),
  });
  if (!res.ok) throw new Error(`${path} → ${res.status}`);
  return res.json();
}

async function refresh() {
  try {
    const res = await fetch("/api/state");
    if (res.ok) state.last = await res.json();
  } catch (_) { /* server offline — keep last state */ }
}

function currentPatch() { return state.last?.patch ?? null; }

function editFields() { return state.lfoMode ? LFO_FIELDS : OP_FIELDS; }

function currentFieldValue() {
  const p = currentPatch();
  if (!p) return 0;
  let v;
  if (state.lfoMode) {
    v = [p.lfo_speed, p.lfo_delay, p.lfo_amd, p.lfo_pmd, p.lfo_wave][state.selLfo];
  } else {
    const i = state.selField;
    const op = p.operators[state.selOp];
    const vals = op ? [
      op.freq_coarse, op.freq_fine, op.detune, op.rate1, op.rate2, op.rate3, op.rate4,
      op.level1, op.level2, op.level3, op.level4, op.velocity, op.ams, op.waveform,
    ] : [];
    v = vals[i];
  }
  return Number(v) || 0;
}

function fieldsLabel() {
  const p = currentPatch();
  if (!p) return "";
  if (state.lfoMode) return `LFO ${LFO_FIELDS[state.selLfo][0]}`;
  return OP_FIELDS[state.selField][0];
}

/* ── rendering ────────────────────────────────────────────────────────── */
function render() {
  const s = state.last;
  if (!s) return;
  renderLCD(s);
  renderGroups(s);
  renderPresetSelect(s);
  renderOps(s);
  renderEditor(s);
  renderKeyboardState();
}

function renderLCD(s) {
  const p = s.patch;
  $("lcd-patch").textContent = (p?.name ?? "—").toUpperCase();
  const presetName = s.preset_index != null && s.presets
    ? s.presets[s.preset_index]?.name ?? null
    : null;
  const n = s.presets?.length ?? 0;
  $("lcd-preset").textContent = presetName && n
    ? `PRESET ${s.preset_index + 1}/${n}`
    : "CUSTOM";
  $("lcd-algo").textContent = `ALG ${(p?.algorithm ?? 0) + 1}`;
  $("lcd-fb").textContent = `FB ${p?.feedback ?? 0}`;
  $("lcd-vol").textContent = `VOL ${p?.volume ?? 0}`;
  $("lcd-event").textContent = (flashMsg && Date.now() < flashUntil) ? flashMsg : (s.last_event || "ready");
  $("lcd-voices").textContent = `${s.voices ?? 0} voices · ${s.events ?? 0} ev`;
  $("ports").textContent = `${s.ports ?? 0} port(s) · ${s.device ?? "no audio"}`;
  drawEnvelope(p, state.selOp);
}

function drawEnvelope(patch, opIdx) {
  const canvas = $("lcd-envelope");
  const ctx = canvas.getContext("2d");
  const w = canvas.width, h = canvas.height;
  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = "rgba(0,0,0,0.28)";
  ctx.fillRect(0, 0, w, h);
  if (!patch) return;
  const op = patch.operators[opIdx];
  if (!op) return;
  // Y = level (higher up = louder), X = 4 envelope segments
  const yFor = (lvl) => 10 + (1 - lvl / 99) * (h - 20);
  const segX = (i) => 14 + (w - 28) * (i / 3.2);
  ctx.strokeStyle = "rgba(168,240,212,0.9)";
  ctx.lineWidth = 2;
  ctx.lineJoin = "round";
  ctx.beginPath();
  const y0 = yFor(0);
  ctx.moveTo(4, y0);
  ctx.lineTo(segX(0), yFor(op.level1));       // attack
  ctx.lineTo(segX(1), yFor(op.level2));       // decay
  ctx.lineTo(segX(2), yFor(op.level3));       // sustain slope
  ctx.lineTo(segX(3), yFor(op.level4));       // release
  ctx.lineTo(w - 4, yFor(op.level4));
  ctx.stroke();
  // floor markers
  ctx.strokeStyle = "rgba(168,240,212,0.25)";
  ctx.lineWidth = 1;
  ctx.setLineDash([3, 4]);
  for (let g = 0; g <= 99; g += 33) {
    const y = yFor(g);
    ctx.beginPath(); ctx.moveTo(0, y); ctx.lineTo(w, y); ctx.stroke();
  }
  ctx.setLineDash([]);
}

function renderOps(s) {
  const list = $("ops-list");
  list.innerHTML = "";
  const p = s.patch;
  const alg = p.algorithm ?? 0;
  const carriers = ALG_CARRIERS[alg] ?? 1;
  p.operators.forEach((op, i) => {
    const isCarrier = ((carriers >> i) & 1) === 1;
    const li = i;
    const row = document.createElement("li");
    row.className = "ops-row " + (isCarrier ? "carrier" : "mod") + (state.selOp === i && !state.lfoMode ? " selected" : "");
    row.tabIndex = 0;
    row.innerHTML = `
      <span class="ops-name">OP${i + 1}</span>
      <span class="ops-role">${isCarrier ? "CAR" : "MOD"}</span>
      <span class="ops-ratio">${freqRatio(op).toFixed(2)}</span>
      <span class="ops-fb">${i === (feedbackSrc()) ? "↺" : ""}</span>
      <span class="ops-eg">${egSparkline(op)}</span>`;
    row.addEventListener("click", () => selectOperator(li));
    row.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); selectOperator(li); }
    });
    list.appendChild(row);
  });
}

function feedbackSrc() {
  // The algorithm's feedback source is fixed per algorithm (0-based operator index).
  const p = currentPatch();
  if (!p) return -1;
  const alg = Math.max(0, Math.min(31, p.algorithm ?? 0));
  return ALG_FB_SRC[alg];
}

function freqRatio(op) {
  const coarse = op.freq_coarse === 0 ? 0.5 : Math.max(op.freq_coarse, 1);
  return coarse * (1 + op.freq_fine / 100);
}

const BARS = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
function egSparkline(op) {
  // 4-segment envelope, crude sparkline for display.
  const levels = [op.level1, op.level2, op.level3, op.level4].map(v => BARS[Math.min(7, Math.floor((v / 99) * 8))]);
  return levels.join("");
}

function renderEditor(s) {
  const p = s.patch;
  if (!p) return;
  const fields = editFields();
  const idx = state.lfoMode ? state.selLfo : state.selField;
  const [label, lo, hi] = fields[idx];
  $("editor-field-name").textContent = fieldsLabel();
  $("editor-field-value").textContent = String(currentFieldValue());
  const v = currentFieldValue();
  const pct = Math.round(((v - lo) / (hi - lo || 1)) * 100);
  $("editor-bar").style.width = `${pct}%`;
  // knob indicator: -135°..+135°
  const angle = -135 + (pct / 100) * 270;
  $("knob-indicator").style.transform = `rotate(${angle}deg)`;
  // LFO mode button state
  $("lfo-toggle").textContent = state.lfoMode ? "LFO: ON" : "LFO: OFF";
  $("lfo-toggle").setAttribute("aria-pressed", String(state.lfoMode));
  $("editor-field-hint").textContent = state.lfoMode
    ? "LFO edit — use LFO ◀ ▶ to tweak"
    : `Op ${state.selOp + 1} · ←/→ or drag to adjust`;
}

/* ── operator selection ──────────────────────────────────────────────── */
function selectOperator(i) {
  state.selOp = i;
  state.lfoMode = false;
  render();
}

function adjustSelected(delta) {
  const p = currentPatch();
  if (!p) return;
  const fields = editFields();
  const idx = state.lfoMode ? state.selLfo : state.selField;
  const [_label, lo, hi] = fields[idx];
  const v = currentFieldValue();
  const nv = Math.max(lo, Math.min(hi, v + delta));
  if (nv === v) return;
  if (state.lfoMode) {
    api("/api/lfo", { field: idx, value: nv }).catch(console.error);
  } else {
    api("/api/operator", { op: state.selOp, field: idx, value: nv }).catch(console.error);
  }
  render();
}

/* ── keyboard (piano) ────────────────────────────────────────────────── */
/* 2 octaves: C4..B5 (60..83). White keys: 14. Black keys: 10. */
const WHITE_NOTES = [60, 62, 64, 65, 67, 69, 71, 72, 74, 76, 77, 79, 81, 83];
const BLACK_NOTES = [
  [0, 61], [1, 63], [3, 66], [4, 68], [5, 70],
  [7, 73], [8, 75], [10, 78], [11, 80], [12, 82],
];
const BLACK_WIDTH_PCT = 3.6;   // percent of keyboard width
const WHITE_COUNT = WHITE_NOTES.length;

function buildKeyboard() {
  const kb = $("keyboard");
  kb.innerHTML = "";
  // white keys first (flex row), black keys absolutely positioned
  for (let i = 0; i < WHITE_NOTES.length; i++) {
    const note = WHITE_NOTES[i];
    const key = document.createElement("div");
    key.className = "key";
    key.tabIndex = 0;
    key.dataset.note = String(note);
    const label = document.createElement("span");
    label.className = "key-name";
    label.textContent = NOTE_NAMES[note % 12] + (Math.floor(note / 12) - 1);
    key.appendChild(label);
    kb.appendChild(key);
  }
  for (const [wi, note] of BLACK_NOTES) {
    const key = document.createElement("div");
    key.className = "key black";
    key.tabIndex = 0;
    key.dataset.note = String(note);
    key.style.left = ((wi + 1) / WHITE_COUNT * 100) + "%";
    kb.appendChild(key);
  }
  // wire pointer / keyboard events
  document.querySelectorAll("#keyboard .key").forEach((el) => {
    const note = Number(el.dataset.note);
    el.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      el.setPointerCapture(e.pointerId);
      el.classList.add("active");
      noteOn(note);
      const up = () => {
        el.classList.remove("active");
        noteOff(note);
        el.removeEventListener("pointerup", up);
        el.removeEventListener("pointercancel", up);
        el.removeEventListener("lostpointercapture", up);
      };
      el.addEventListener("pointerup", up);
      el.addEventListener("pointercancel", up);
      el.addEventListener("lostpointercapture", up);
    });
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        if (!el.classList.contains("active")) {
          el.classList.add("active");
          noteOn(note);
        }
      }
    });
    el.addEventListener("keyup", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        el.classList.remove("active");
        noteOff(note);
      }
    });
  });
}

function renderKeyboardState() { /* active states are managed by events */ }

async function noteOn(note) {
  state.pressedKeys.add(note);
  try { await api("/api/note", { note, velocity: 100, on: true }); } catch (_) {}
}

async function noteOff(note) {
  state.pressedKeys.delete(note);
  try { await api("/api/note", { note, on: false }); } catch (_) {}
}

/* ── stuck-note safety net ──────────────────────────────────────────────
 * pointerup/keyup can be lost when the window loses focus or the tab is
 * hidden mid-note (alt-tab, window switch, notification click). The engine
 * would hold those voices forever (POLY PAD sustains while a key is held),
 * so release every key the GUI currently has down whenever focus is lost. */
function releaseHeldKeys() {
  if (state.pressedKeys.size === 0) return;
  const notes = Array.from(state.pressedKeys);
  state.pressedKeys.clear();
  for (const n of notes) {
    const el = document.querySelector(`#keyboard .key[data-note="${n}"]`);
    if (el) el.classList.remove("active");
    api("/api/note", { note: n, on: false }).catch(() => {});
  }
}
window.addEventListener("blur", releaseHeldKeys);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) releaseHeldKeys();
});

/* ── computer keyboard ───────────────────────────────────────────────── */
/* a=C4  w=C#4  s=D4  e=D#4  d=E4  f=F4  t=F#4  g=G4  y=G#4  h=A4  u=A#4  j=B4  k=C5
 * Shift+a..k → the 2nd octave (C5..C6) … k-shift = D5 */
const keyNoteLatched = {};
const KB_MAP = {
  a: 60, w: 61, s: 62, e: 63, d: 64, f: 65, t: 66, g: 67, y: 68, h: 69, u: 70, j: 71, k: 72,
};

function keyAction(e) {
  const t = e.target;
  if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable)) return;
  const key = e.key.toLowerCase();
  if (!("awsedftgyhujk".includes(key) && e.key.length === 1)) {
    if (e.type === "keydown" && !e.repeat) {
      if (key === "l") toggleLfoMode();
      else if (key === "arrowleft") adjustSelected(-1);
      else if (key === "arrowright") adjustSelected(1);
      else if (key === "arrowup") adjustSelected(5);
      else if (key === "arrowdown") adjustSelected(-5);
      else if (key === "tab") { e.preventDefault(); nextField(); }
      else if (key === "enter") { e.preventDefault(); $("audition").click(); }
      else if (key === "[") cycleGroup(-1);
      else if (key === "]") cycleGroup(1);
      else if (key === ",") cyclePreset(-1);
      else if (key === ".") cyclePreset(1);
    }
    return;
  }
  const base = KB_MAP[key];
  if (base == null) return;
  if (e.type === "keydown" && !e.repeat) {
    const note = base + (e.shiftKey ? 12 : 0);
    keyNoteLatched[key] = note;
    noteOn(note);
  } else if (e.type === "keyup") {
    const note = keyNoteLatched[key] ?? (base + (e.shiftKey ? 12 : 0));
    delete keyNoteLatched[key];
    noteOff(note);
  }
  e.preventDefault();
}

/* ── knob drag ───────────────────────────────────────────────────────── */
function bindKnob() {
  const knob = $("edit-knob");
  let dragging = false;
  let lastY = 0;
  const onMove = (e) => {
    if (!dragging) return;
    const dy = lastY - e.clientY;
    lastY = e.clientY;
    if (Math.abs(dy) < 3) return;
    const fields = editFields();
    const idx = state.lfoMode ? state.selLfo : state.selField;
    const [_label, lo, hi] = fields[idx];
    const v = currentFieldValue();
    const step = Math.max(1, Math.round((hi - lo) / 40));
    const dir = Math.max(-1, Math.min(1, Math.round(dy / 4)));
    const nv = Math.max(lo, Math.min(hi, v + dir * step));
    adjustTo(nv);
  };
  knob.addEventListener("pointerdown", (e) => {
    dragging = true; lastY = e.clientY;
    knob.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  knob.addEventListener("pointermove", onMove);
  knob.addEventListener("pointerup", () => { dragging = false; });
  knob.addEventListener("pointercancel", () => { dragging = false; });
  knob.addEventListener("wheel", (e) => {
    e.preventDefault();
    const fields = editFields();
    const idx = state.lfoMode ? state.selLfo : state.selField;
    const [_l, lo, hi] = fields[idx];
    const v = currentFieldValue();
    const step = Math.max(1, Math.round((hi - lo) / 50));
    const nv = Math.max(lo, Math.min(hi, v + (e.deltaY < 0 ? step : -step)));
    adjustTo(nv);
  }, { passive: false });
}

function adjustTo(nv) {
  const p = currentPatch();
  if (!p) return;
  const fields = editFields();
  const idx = state.lfoMode ? state.selLfo : state.selField;
  if (state.lfoMode) {
    api("/api/lfo", { field: idx, value: nv }).catch(console.error);
  } else {
    api("/api/operator", { op: state.selOp, field: idx, value: nv }).catch(console.error);
  }
  render();
}

/* ── modal (save/load) ───────────────────────────────────────────────── */
function openModal(mode) {
  state.modalMode = mode;
  $("modal-title").textContent = mode === "save" ? "SAVE PATCH" : "LOAD PATCH";
  const p = currentPatch();
  $("modal-input").value = mode === "save" ? (p?.name ?? "PATCH").toUpperCase().replace(/[^A-Z0-9_-]+/g, "_") : "";
  $("modal-backdrop").hidden = false;
  setTimeout(() => { $("modal-input").focus(); $("modal-input").select(); }, 0);
}
function closeModal() {
  $("modal-backdrop").hidden = true;
  state.modalMode = null;
}
function commitModal() {
  const name = $("modal-input").value.trim();
  if (!name) { flash("enter a name"); return; }
  const mode = state.modalMode;
  closeModal();
  if (mode === "save") {
    api("/api/save", { name }).then(() => flash(`saved ${name}`)).catch(() => flash("save failed"));
  } else {
    api("/api/load", { name }).then(() => refresh().then(render)).catch(() => flash("load failed"));
  }
}
let flashMsg = null;
let flashUntil = 0;
function flash(msg) {
  flashMsg = msg;
  flashUntil = Date.now() + 2500;
}

/* ── transport buttons ───────────────────────────────────────────────── */
function wireTransport() {
  $("preset-prev").addEventListener("click", () => cyclePreset(-1));
  $("preset-next").addEventListener("click", () => cyclePreset(1));
  $("preset-select").addEventListener("change", (e) => {
    const index = Number(e.target.value);
    if (!Number.isInteger(index)) return;
    api("/api/preset", { index }).catch(console.error).then(() => refresh().then(render));
  });
  $("audition").addEventListener("click", () => api("/api/audition").catch(console.error));
  $("all-notes-off").addEventListener("click", () => api("/api/all-notes-off").catch(console.error));
  $("save").addEventListener("click", () => openModal("save"));
  $("load").addEventListener("click", () => openModal("load"));
  $("prev-op").addEventListener("click", () => selectOperator(Math.max(0, state.selOp - 1)));
  $("next-op").addEventListener("click", () => selectOperator(Math.min(5, state.selOp + 1)));
  $("prev-field").addEventListener("click", () => prevField());
  $("next-field").addEventListener("click", () => nextField());
  $("algo-prev").addEventListener("click", () => cycleAlgorithm(-1));
  $("algo-next2").addEventListener("click", () => cycleAlgorithm(1));
  $("vol-down").addEventListener("click", () => adjustVolume(-5));
  $("vol-up").addEventListener("click", () => adjustVolume(5));
  $("lfo-toggle").addEventListener("click", toggleLfoMode);
  $("modal-ok").addEventListener("click", commitModal);
  $("modal-cancel").addEventListener("click", closeModal);
  $("modal-input").addEventListener("keydown", (e) => {
    if (e.key === "Enter") commitModal();
    if (e.key === "Escape") closeModal();
  });
  $("modal-backdrop").addEventListener("click", (e) => { if (e.target === e.currentTarget) closeModal(); });
}

/* ── instrument groups ───────────────────────────────────────────────── */
/* Bank instruments carry a `group` field (piano / e.piano / organ / strings
 * / synth). The tab bar filters the preset dropdown; ◀▶ PRESET and , . cycle
 * within the active group; [ ] jumps between groups. */

function filteredPresets(s) {
  if (!s || !s.presets) return [];
  return state.group == null ? s.presets : s.presets.filter((p) => p.group === state.group);
}

function buildGroupBar() {
  const bar = $("group-bar");
  bar.innerHTML = "";
  const mk = (label, value, title) => {
    const b = document.createElement("button");
    b.textContent = label;
    b.dataset.group = value === null ? "" : value;
    b.title = title;
    b.setAttribute("role", "tab");
    b.addEventListener("click", () => setGroup(value));
    bar.appendChild(b);
  };
  mk("ALL", null, "All instrument groups");
  for (const g of GROUPS) mk(g.toUpperCase(), g, `Show ${g} instruments`);
}

function renderGroups(s) {
  const counts = {};
  for (const p of s.presets ?? []) counts[p.group] = (counts[p.group] ?? 0) + 1;
  for (const b of $("group-bar").children) {
    const g = b.dataset.group || null;
    const active = (state.group ?? null) === g;
    b.classList.toggle("active", active);
    b.setAttribute("aria-selected", String(active));
    b.textContent = g === null
      ? `ALL ${s.presets?.length ?? 0}`
      : `${g.toUpperCase()} ${counts[g] ?? 0}`;
  }
}

function renderPresetSelect(s) {
  const sel = $("preset-select");
  const list = filteredPresets(s);
  const key = `${state.group ?? "all"}|${list.map((p) => p.index + ":" + p.name).join("|")}`;
  if (key !== state.presetsKey) {
    state.presetsKey = key;
    sel.innerHTML = "";
    for (const p of list) {
      const opt = document.createElement("option");
      opt.value = String(p.index);
      opt.textContent = `${String(p.index + 1).padStart(3, " ")} · ${p.name}`;
      sel.appendChild(opt);
    }
  }
  if (s.preset_index != null && list.some((p) => p.index === s.preset_index)) {
    sel.value = String(s.preset_index);
  } else {
    sel.value = "";
  }
}

function setGroup(g) {
  state.group = g;
  render();
}

function cycleGroup(dir) {
  const n = GROUPS.length;
  const cur = state.group == null ? -1 : GROUPS.indexOf(state.group);
  const next = cur < 0 ? (dir > 0 ? 0 : n - 1) : (cur + dir + n) % n;
  state.group = GROUPS[next];
  render();
}

function cyclePreset(dir) {
  const s = state.last;
  const list = filteredPresets(s);
  if (!list.length) return;
  const pos = s.preset_index == null ? -1 : list.findIndex((p) => p.index === s.preset_index);
  const next = list[(pos + dir + list.length) % list.length] ?? list[0];
  api("/api/preset", { index: next.index }).catch(console.error).then(() => refresh().then(render));
}

function cycleAlgorithm(delta) {
  const p = currentPatch();
  if (!p) return;
  const v = Math.max(0, Math.min(31, p.algorithm + delta));
  api("/api/patch", { algorithm: v }).catch(console.error).then(() => refresh().then(render));
}

function adjustVolume(delta) {
  const p = currentPatch();
  if (!p) return;
  const v = Math.max(0, Math.min(99, p.volume + delta));
  api("/api/patch", { volume: v }).catch(console.error).then(() => refresh().then(render));
}

function prevField() {
  const fields = editFields();
  if (state.lfoMode) state.selLfo = (state.selLfo + fields.length - 1) % fields.length;
  else state.selField = (state.selField + fields.length - 1) % fields.length;
  render();
}
function nextField() {
  const fields = editFields();
  if (state.lfoMode) state.selLfo = (state.selLfo + 1) % fields.length;
  else state.selField = (state.selField + 1) % fields.length;
  render();
}

function toggleLfoMode() {
  state.lfoMode = !state.lfoMode;
  state.selLfo = 0;
  render();
}

/* ── init ────────────────────────────────────────────────────────────── */
async function main() {
  // Insert the LFO toggle button into the editor controls (keeps the HTML
  // untouched for the initial brand layout).
  const ctl = document.querySelector(".edit-controls");
  const lfoBtn = document.createElement("button");
  lfoBtn.id = "lfo-toggle";
  lfoBtn.title = "Toggle LFO editing";
  lfoBtn.style.fontSize = "11px";
  ctl.appendChild(lfoBtn);

  buildKeyboard();
  bindKnob();
  buildGroupBar();
  wireTransport();

  window.addEventListener("keydown", keyAction);
  window.addEventListener("keyup", keyAction);
  window.addEventListener("blur", () => {
    for (const n of [...state.pressedKeys]) { noteOff(n); }
  });

  await refresh();
  render();
  setInterval(async () => { await refresh(); render(); }, 250);
}

main().catch((e) => console.error(e));
