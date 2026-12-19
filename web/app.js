/* SYNTH2 STUDIO — a dark hardware control surface for the synth server.
 *
 * The browser is a pure client: it polls GET /api/state every 250 ms for the
 * patch + telemetry and sends JSON POSTs for every edit, preset, note or
 * transport action. Everything is keyboard- and pointer-friendly, and the
 * whole UI is offline (no CDNs, no web fonts).
 *
 * Field indices and ranges mirror src/edit.rs (authoritative); the algorithm
 * tables mirror src/dx7/algorithm.rs; the LFO formulas mirror
 * src/dx7/operator.rs (lfo_speed_to_hz / lfo_delay_to_sec).
 */
"use strict";

/* ── constants ──────────────────────────────────────────────────────────── */
const OP_FIELDS = [
  ["Freq Coarse", 0, 31], ["Freq Fine", 0, 99], ["Detune", -7, 7],
  ["Rate 1 · A", 0, 99], ["Rate 2 · D", 0, 99], ["Rate 3 · S", 0, 99], ["Rate 4 · R", 0, 99],
  ["Level 1", 0, 99], ["Level 2", 0, 99], ["Level 3", 0, 99], ["Level 4", 0, 99],
  ["Velocity", 0, 7], ["Ams · LFO", 0, 3], ["Waveform", 0, 35],
  ["Rate Scaling", 0, 7], ["KLS Break", 0, 99], ["KLS L Depth", 0, 99], ["KLS R Depth", 0, 99],
  ["KLS L Curve", 0, 3], ["KLS R Curve", 0, 3],
  ["Output Level", 0, 99], ["Fixed Freq", 0, 10000],
];
const OP_KEYS = [
  "freq_coarse", "freq_fine", "detune",
  "rate1", "rate2", "rate3", "rate4",
  "level1", "level2", "level3", "level4",
  "velocity", "ams", "waveform",
  "rate_scaling",
  "kls_breakpoint", "kls_left_depth", "kls_right_depth", "kls_left_curve", "kls_right_curve",
  "output_level", "fixed_freq_hz",
];
const WAVE_NAMES = ["blank", "sine"];
for (let h = 2; h <= 32; h++) WAVE_NAMES.push(`sine+${h}`);
WAVE_NAMES.push("saw", "square", "pulse 25%");
const KLS_CURVES = ["-LIN", "-EXP", "+EXP", "+LIN"];
const LFO_WAVE_NAMES = ["tri", "saw↓", "saw↑", "sqr", "sine", "S&H"];

/* The 32 DX7 algorithms. Bit i (0-based) = operator i+1 is a carrier.
 * ALG_FB[2a]/ALG_FB[2a+1] = feedback source/destination (0-based) for
 * algorithm a. ALG_MODS[a][i] is a bitmask of the operators modulating i.
 * Values mirror src/dx7/algorithm.rs (authoritative). */
const ALG_CARRIERS = [
  5, 5, 9, 9, 21, 21, 5, 5,
  5, 9, 9, 5, 5, 5, 5, 1,
  1, 1, 25, 11, 27, 29, 27, 31,
  31, 11, 11, 37, 23, 39, 31, 63,
];
const ALG_FB = [
  5, 5, 1, 1, 5, 5, 3, 5, 5, 5, 4, 5, 5, 5, 3, 3,
  1, 1, 2, 2, 5, 5, 1, 1, 5, 5, 5, 5, 1, 1, 5, 5,
  1, 1, 2, 2, 5, 5, 2, 2, 2, 2, 5, 5, 5, 5, 5, 5,
  5, 5, 5, 5, 2, 2, 4, 4, 5, 5, 4, 4, 5, 5, 5, 5,
];
const ALG_MODS = [
  [2, 0, 8, 16, 32, 0], [2, 0, 8, 16, 32, 0], [2, 4, 0, 16, 32, 0], [2, 4, 0, 16, 32, 0],
  [2, 0, 8, 0, 32, 0], [2, 0, 8, 0, 32, 0], [2, 0, 24, 0, 32, 0], [2, 0, 24, 0, 32, 0],
  [2, 0, 24, 0, 32, 0], [2, 4, 0, 48, 0, 0], [2, 4, 0, 48, 0, 0], [2, 0, 56, 0, 0, 0],
  [2, 0, 56, 0, 0, 0], [2, 0, 8, 48, 0, 0], [2, 0, 8, 48, 0, 0], [22, 0, 8, 0, 32, 0],
  [22, 0, 8, 0, 32, 0], [14, 0, 0, 16, 32, 0], [2, 4, 0, 32, 32, 0], [4, 4, 0, 48, 0, 0],
  [4, 4, 0, 32, 32, 0], [2, 0, 32, 32, 32, 0], [0, 4, 0, 32, 32, 0], [0, 0, 32, 32, 32, 0],
  [0, 0, 0, 32, 32, 0], [0, 4, 0, 48, 0, 0], [0, 4, 0, 48, 0, 0], [2, 0, 8, 16, 0, 0],
  [0, 0, 8, 0, 32, 0], [0, 0, 8, 16, 0, 0], [0, 0, 0, 0, 32, 0], [0, 0, 0, 0, 0, 0],
];

/* Instrument groups (mirrors src/dx7/bank.rs GROUPS — authoritative). */
const GROUPS = ["piano", "e.piano", "organ", "strings", "synth"];
const NOTE_NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/* INIT PATCH defaults (mirror Patch::default / OperatorPatch::default in
 * src/dx7/patch.rs) — double-click resets controls to these values. */
const INIT_OP = {
  freq_coarse: 1, freq_fine: 0, detune: 0,
  rate1: 50, rate2: 40, rate3: 30, rate4: 40,
  level1: 69, level2: 54, level3: 39, level4: 29,
  velocity: 0, ams: 0, waveform: 1, rate_scaling: 0,
  kls_breakpoint: 0, kls_left_depth: 0, kls_right_depth: 0,
  kls_left_curve: 0, kls_right_curve: 0,
  output_level: 99, fixed_freq_hz: 0,
};
const INIT_PATCH = {
  feedback: 3, volume: 75, lfo_speed: 30, lfo_delay: 0, lfo_amd: 0, lfo_pmd: 0, lfo_wave: 4,
  reverb_mix: 0, reverb_decay: 55, reverb_damp: 45, chorus_mix: 0, osc_key_sync: true,
};

/* Layout-independent QWERTY playback row (e.code -> semitones above the
 * keyboard window base): A W S E D F T G Y H U J K = C C# D D# E F F# G G#
 * A A# B C. Z / X shift the window an octave down / up. */
const KEY_NOTE_CODES = {
  KeyA: 0, KeyW: 1, KeyS: 2, KeyE: 3, KeyD: 4, KeyF: 5, KeyT: 6,
  KeyG: 7, KeyY: 8, KeyH: 9, KeyU: 10, KeyJ: 11, KeyK: 12,
};

/* ── state ──────────────────────────────────────────────────────────────── */
const state = {
  last: null,
  selOp: 0,
  group: null,          // group filter for the preset dropdown (null = ALL)
  query: "",            // free-text bank search (case-insensitive substring)
  presetsKey: "",       // cache so the <select> only rebuilds when the list changes
  pressedKeys: new Set(),
  kbdBase: 48,          // C3; Oct ± shifts by 12
  sustain: false,
  solo: -1,
  mute: [false, false, false, false, false, false],
  stash: [null, null, null, null, null, null],  // levels stashed while muted
  copied: null,         // copied operator (array of 20 values)
  edits: {},            // per-control freshness timestamps (optimistic UI)
  envDrag: null,        // { op, rates[4], levels[4] } while dragging the ADSR
  modalMode: null,
};
const kbLatched = {};   // QWERTY key -> latched MIDI note

/* ── tiny helpers ───────────────────────────────────────────────────────── */
function $(id) { return document.getElementById(id); }
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

async function api(path, body) {
  const res = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body ?? {}),
  });
  if (!res.ok) throw new Error(`${path} → ${res.status}`);
  return res.json();
}

async function getJson(path) {
  const res = await fetch(path);
  if (!res.ok) throw new Error(`${path} → ${res.status}`);
  return res.json();
}

async function refresh() {
  try { state.last = await getJson("/api/state"); } catch (_) { /* keep last */ }
}

function currentPatch() { return state.last?.patch ?? null; }
function noteName(midi) { return NOTE_NAMES[((midi % 12) + 12) % 12] + (Math.floor(midi / 12) - 1); }

/* Optimistic UI: a control edited within the last 900 ms is never
 * overwritten by a polled /api/state value (prevents slider snap-back). */
function touch(key) { state.edits[key] = Date.now(); }
function isFresh(key) { return Date.now() - (state.edits[key] ?? 0) < 900; }

/* Per-key POST coalescing: rapid slider/drag input fires at most one
 * request per key per animation frame. */
const pendingSets = new Map();
let flushRaf = 0;
function queueSet(key, fn) {
  touch(key);
  pendingSets.set(key, fn);
  if (!flushRaf) {
    flushRaf = requestAnimationFrame(() => {
      flushRaf = 0;
      const fns = [...pendingSets.values()];
      pendingSets.clear();
      for (const fn of fns) fn().catch(console.error);
    });
  }
}

function postPatch(fields) { return api("/api/patch", fields); }
function postOperator(op, field, value) { return api("/api/operator", { op, field, value }); }
function postLfo(field, value) { return api("/api/lfo", { field, value }); }

/* op ratio display: coarse_ratio × fine_mult (mirrors Patch::op_multiplier) */
function opRatio(op) {
  const coarse = op.freq_coarse === 0 ? 0.5 : op.freq_coarse;
  return coarse * (1 + op.freq_fine / 100);
}
function carriersOf(alg) { return ALG_CARRIERS[clamp(alg, 0, 31)] ?? 1; }
function fbPair(alg) {
  const a = clamp(alg, 0, 31);
  return [ALG_FB[2 * a], ALG_FB[2 * a + 1]];
}

/* ── shared parameter-control binding (bindParamControl) ──────────────────
 * Every slider/number pair supports: wheel ±1 (Shift ±5), Shift+drag fine
 * precision, double-click reset to the INIT PATCH value, and optimistic
 * local state so polling never snaps the control back mid-edit. */
function bindParamControl(range, num, opts) {
  const { lo, hi, get, set, def, badge, fmt } = opts;
  // key may be a string or a function (the selected-operator controls
  // re-target when the user picks a different operator).
  const keyOf = () => (typeof opts.key === "function" ? opts.key() : opts.key);
  const apply = (v) => {
    v = clamp(Math.round(Number(v)), lo, hi);
    if (!Number.isFinite(v)) return;
    if (num && document.activeElement !== num) num.value = v;
    if (range.value !== String(v)) range.value = v;
    queueSet(keyOf(), () => set(v));
    if (badge) badge.textContent = fmt ? fmt(v) : "";
  };
  range.addEventListener("input", () => apply(range.value));
  if (num) num.addEventListener("change", () => apply(num.value));
  const wheel = (e) => {
    e.preventDefault();
    const step = e.shiftKey ? 5 : 1;
    apply(Number(range.value) + (e.deltaY < 0 ? step : -step));
  };
  range.addEventListener("wheel", wheel, { passive: false });
  if (num) num.addEventListener("wheel", wheel, { passive: false });
  const reset = () => apply(def);
  range.addEventListener("dblclick", reset);
  if (num) num.addEventListener("dblclick", reset);
  // Shift+drag: take over the pointer for fine (1 unit per 6 px) stepping.
  range.addEventListener("pointerdown", (e) => {
    if (!e.shiftKey) return;
    e.preventDefault();
    range.setPointerCapture(e.pointerId);
    let lastX = e.clientX;
    const move = (ev) => {
      const dx = ev.clientX - lastX;
      if (Math.abs(dx) < 6) return;
      lastX = ev.clientX;
      apply(Number(range.value) + Math.sign(dx));
    };
    const up = () => {
      range.removeEventListener("pointermove", move);
      range.removeEventListener("pointerup", up);
      range.removeEventListener("pointercancel", up);
    };
    range.addEventListener("pointermove", move);
    range.addEventListener("pointerup", up);
    range.addEventListener("pointercancel", up);
  });
}

/* Sync one bound control from the server snapshot (skipped while fresh). */
function syncParam(c) {
  const v = c.get();
  if (!isFresh(c.key)) {
    c.range.value = v;
    if (c.num) c.num.value = v;
  }
  if (c.badge) c.badge.textContent = c.fmt ? c.fmt(Number(c.range.value)) : "";
}

/* ── param row builder ──────────────────────────────────────────────────── */
function paramRow(label, lo, hi, opts = {}) {
  const row = document.createElement("div");
  row.className = "param-row";
  const lab = document.createElement("label");
  lab.textContent = label;
  const range = document.createElement("input");
  range.type = "range";
  range.min = lo; range.max = hi; range.step = 1;
  const num = document.createElement("input");
  num.type = "number";
  num.min = lo; num.max = hi; num.step = 1;
  let badgeEl = null;
  if (opts.badge) {
    badgeEl = document.createElement("span");
    badgeEl.className = "badge" + (opts.badgeClass ? ` ${opts.badgeClass}` : "");
  }
  row.append(lab, range, num);
  if (badgeEl) row.append(badgeEl);
  return { row, range, num, badge: badgeEl };
}

/* ── LFO panel ──────────────────────────────────────────────────────────── */
const lfoControls = [];

function buildLfoPanel() {
  const waves = $("lfo-waves");
  LFO_WAVE_NAMES.forEach((name, i) => {
    const b = document.createElement("button");
    b.textContent = name;
    b.dataset.wave = String(i);
    b.title = `LFO wave ${i}: ${name}`;
    b.addEventListener("click", () => {
      touch("lfo:4");
      postLfo(4, i).then(() => refresh()).catch(console.error);
      render();
    });
    waves.appendChild(b);
  });

  const host = $("lfo-sliders");
  const defs = [
    { field: 0, label: "Speed", badge: (v) => `${(0.1 * Math.pow(2, v / 14.9)).toFixed(2)} Hz`, def: INIT_PATCH.lfo_speed },
    { field: 1, label: "Delay", badge: (v) => `${(v * 0.05).toFixed(2)} s`, def: INIT_PATCH.lfo_delay },
    { field: 2, label: "AMD", badge: null, def: INIT_PATCH.lfo_amd },
    { field: 3, label: "PMD", badge: null, def: INIT_PATCH.lfo_pmd },
  ];
  for (const d of defs) {
    const p = paramRow(d.label, 0, 99, { badge: !!d.badge });
    host.appendChild(p.row);
    const c = {
      key: `lfo:${d.field}`,
      range: p.range, num: p.num, badge: p.badge, fmt: d.badge,
      get: () => currentPatch()?.[`lfo_${["speed", "delay", "amd", "pmd"][d.field]}`] ?? d.def,
    };
    bindParamControl(p.range, p.num, {
      key: c.key, lo: 0, hi: 99, def: d.def, get: c.get, badge: c.badge, fmt: d.badge,
      set: (v) => postLfo(d.field, v),
    });
    lfoControls.push(c);
  }
}

function renderLfo(s) {
  const p = s.patch;
  for (const c of lfoControls) syncParam(c);
  for (const b of $("lfo-waves").children) {
    b.classList.toggle("active", Number(b.dataset.wave) === (p?.lfo_wave ?? INIT_PATCH.lfo_wave));
  }
}

/* ── master FX rack (reverb + chorus, POST /api/patch) ───────────────────── */
const fxControls = [];

function buildFxPanel() {
  const host = $("fx-sliders");
  const defs = [
    { key: "reverb_mix", label: "Reverb Mix", def: INIT_PATCH.reverb_mix },
    { key: "reverb_decay", label: "Reverb Decay", def: INIT_PATCH.reverb_decay },
    { key: "reverb_damp", label: "Reverb Damp", def: INIT_PATCH.reverb_damp },
    { key: "chorus_mix", label: "Chorus Mix", def: INIT_PATCH.chorus_mix },
  ];
  for (const d of defs) {
    const p = paramRow(d.label, 0, 99);
    host.appendChild(p.row);
    const c = {
      key: `patch:${d.key}`,
      range: p.range, num: p.num, badge: p.badge,
      get: () => currentPatch()?.[d.key] ?? d.def,
    };
    bindParamControl(p.range, p.num, {
      key: c.key, lo: 0, hi: 99, def: d.def, get: c.get,
      set: (v) => postPatch({ [d.key]: v }),
    });
    fxControls.push(c);
  }
}

function renderFx() {
  for (const c of fxControls) syncParam(c);
}

/* ── algorithm SVG diagram ──────────────────────────────────────────────── */
let algSig = "";

function renderAlg(s) {
  const p = s.patch;
  const alg = p?.algorithm ?? 0;
  $("alg-label").textContent = `${String(alg + 1).padStart(2, "0")}/32`;
  if (!isFresh("patch:feedback")) {
    $("feedback").value = p?.feedback ?? INIT_PATCH.feedback;
    $("feedback-val").textContent = String(p?.feedback ?? INIT_PATCH.feedback);
  }
  // Oscillator key-sync toggle (optimistic: a fresh local toggle is not
  // snapped back by the poll).
  const ks = $("key-sync");
  if (!isFresh("patch:osc_key_sync")) {
    const on = p?.osc_key_sync ?? INIT_PATCH.osc_key_sync;
    ks.classList.toggle("on", on);
    ks.setAttribute("aria-pressed", String(on));
  }

  const sig = `${alg}|${state.selOp}|${state.mute.map((m) => (m ? 1 : 0)).join("")}`;
  if (sig === algSig) return;
  algSig = sig;

  const svg = $("alg-svg");
  const W = 340, boxW = 44, boxH = 30;
  const mods = ALG_MODS[clamp(alg, 0, 31)];
  const carriers = carriersOf(alg);
  const [fbSrc, fbDst] = fbPair(alg);

  // Topological depth: ops that are modulated by others sit lower.
  const depth = new Array(6).fill(0);
  const calc = (i) => {
    if (depth[i]) return depth[i];
    let d = 0;
    for (let j = 0; j < 6; j++) {
      if ((mods[i] >> j) & 1) d = Math.max(d, calc(j) + 1);
    }
    depth[i] = d;
    return d;
  };
  for (let i = 0; i < 6; i++) calc(i);
  const rows = Math.max(...depth) + 1;

  const yFor = (r) => (rows === 1 ? 96 : 34 + (r * (176 - 34)) / (rows - 1));
  const byRow = new Map();
  for (let i = 0; i < 6; i++) {
    if (!byRow.has(depth[i])) byRow.set(depth[i], []);
    byRow.get(depth[i]).push(i);
  }
  const pos = new Array(6);
  for (const [r, ops] of byRow) {
    const y = yFor(r);
    ops.forEach((op, k) => {
      pos[op] = { x: ((k + 0.5) * W) / ops.length, y };
    });
  }

  let out = `<defs>
    <marker id="alg-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M0,0 L8,4 L0,8 z" fill="#475069"/>
    </marker>
    <marker id="alg-arrow-fb" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M0,0 L8,4 L0,8 z" fill="#fbbf24"/>
    </marker>
  </defs>`;

  // Modulation edges (j modulates i): curve from j's bottom to i's top.
  for (let i = 0; i < 6; i++) {
    for (let j = 0; j < 6; j++) {
      if (!((mods[i] >> j) & 1)) continue;
      const a = pos[j], b = pos[i];
      const x1 = a.x, y1 = a.y + boxH / 2;
      const x2 = b.x, y2 = b.y - boxH / 2 - 2;
      let d;
      if (Math.abs(a.y - b.y) < 1) {
        // Same row: bow around below the boxes.
        const bow = a.y + boxH / 2 + 26;
        d = `M ${x1} ${y1} C ${x1} ${bow}, ${x2} ${bow}, ${x2} ${y2}`;
      } else {
        d = `M ${x1} ${y1} C ${x1} ${(y1 + y2) / 2}, ${x2} ${(y1 + y2) / 2}, ${x2} ${y2}`;
      }
      out += `<path class="alg-edge" d="${d}" marker-end="url(#alg-arrow)"/>`;
    }
  }

  // Feedback loop (amber, dashed).
  const fs = pos[fbSrc], fd = pos[fbDst];
  if (fbSrc === fbDst) {
    out += `<path class="alg-fb-edge" marker-end="url(#alg-arrow-fb)"
      d="M ${fs.x + boxW / 2} ${fs.y - 6} C ${fs.x + boxW / 2 + 26} ${fs.y - 22}, ${fs.x + boxW / 2 + 26} ${fs.y + 22}, ${fs.x + boxW / 2} ${fs.y + 6}"/>`;
  } else {
    out += `<path class="alg-fb-edge" marker-end="url(#alg-arrow-fb)"
      d="M ${fs.x} ${fs.y + boxH / 2} C ${fs.x} ${fs.y + 60}, ${fd.x} ${fd.y + 60}, ${fd.x} ${fd.y + boxH / 2 + 2}"/>`;
  }

  // Output bus: every carrier feeds the cyan bus at the bottom.
  const carrierList = [];
  for (let i = 0; i < 6; i++) if ((carriers >> i) & 1) carrierList.push(i);
  const busY = 224;
  const xs = carrierList.map((i) => pos[i].x);
  if (xs.length) {
    out += `<path class="alg-bus" d="M ${Math.min(...xs)} ${busY} L ${Math.max(...xs)} ${busY}"/>`;
    for (const i of carrierList) {
      const c = pos[i];
      out += `<path class="alg-bus" d="M ${c.x} ${c.y + boxH / 2} L ${c.x} ${busY}"/>`;
      out += `<circle class="alg-bus-dot" cx="${c.x}" cy="${busY}" r="2.6"/>`;
    }
    out += `<text class="alg-role" x="332" y="${busY + 3}" text-anchor="end" fill="#22d3ee">OUT</text>`;
  }

  // Operator boxes (click = select, double-click = mute toggle).
  for (let i = 0; i < 6; i++) {
    const c = pos[i];
    const isCarrier = ((carriers >> i) & 1) === 1;
    const cls = [
      "alg-box",
      isCarrier ? "carrier" : "mod",
      i === fbSrc ? "fb" : "",
      state.selOp === i ? "selected" : "",
      state.mute[i] ? "muted" : "",
    ].filter(Boolean).join(" ");
    out += `<g class="${cls}" data-op="${i}" tabindex="0" role="button" aria-label="Operator ${i + 1}">
      <rect x="${c.x - boxW / 2}" y="${c.y - boxH / 2}" width="${boxW}" height="${boxH}"/>
      <text x="${c.x}" y="${c.y + 1}">OP${i + 1}</text>
      <text class="alg-role" x="${c.x}" y="${c.y + 11}">${isCarrier ? "CAR" : "MOD"}${i === fbSrc ? " ↺" : ""}</text>
    </g>`;
  }
  svg.innerHTML = out;

  svg.querySelectorAll(".alg-box").forEach((g) => {
    const i = Number(g.dataset.op);
    g.addEventListener("click", () => { state.selOp = i; render(); });
    g.addEventListener("dblclick", (e) => { e.preventDefault(); toggleMute(i); });
    g.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); state.selOp = i; render(); }
    });
  });
}

/* ── operator strip ─────────────────────────────────────────────────────── */
let stripSig = "";

function renderOpStrip(s) {
  const p = s.patch;
  if (!p) return;
  const alg = p.algorithm ?? 0;
  const carriers = carriersOf(alg);
  const [fbSrc] = fbPair(alg);

  let sig = `${alg}|${state.selOp}|${state.solo}`;
  p.operators.forEach((op, i) => {
    sig += `|${op.freq_coarse},${op.freq_fine},${op.waveform},${op.level1},${op.level2},${op.level3},${op.level4},${op.fixed_freq_hz ?? 0},${state.mute[i] ? 1 : 0}`;
  });
  if (sig === stripSig) return;
  stripSig = sig;

  const host = $("op-strip");
  host.innerHTML = "";
  p.operators.forEach((op, i) => {
    const isCarrier = ((carriers >> i) & 1) === 1;
    const card = document.createElement("div");
    card.className = "op-card " + (isCarrier ? "carrier" : "mod")
      + (state.selOp === i ? " selected" : "") + (state.mute[i] ? " muted" : "");
    card.tabIndex = 0;
    card.setAttribute("role", "button");
    card.setAttribute("aria-label", `Select operator ${i + 1}`);

    const head = document.createElement("div");
    head.className = "op-card-head";
    head.innerHTML = `<span class="op-name">OP${i + 1}</span>`
      + `<span class="role">${isCarrier ? "CAR" : "MOD"}</span>`
      + (i === fbSrc ? `<span class="fb-badge" title="Feedback source">↺</span>` : "");
    const freq = document.createElement("div");
    freq.className = "op-freq";
    // Fixed-frequency operators (hammer thumps etc.) show their absolute
    // Hz; ratio-mode operators show the keyed multiplier.
    const fixedHz = op.fixed_freq_hz ?? 0;
    freq.textContent = fixedHz > 0 ? `${Math.round(fixedHz)} Hz` : `×${opRatio(op).toFixed(2)}`;
    if (fixedHz > 0) freq.title = "fixed frequency — ignores the keyed note";
    const wave = document.createElement("div");
    wave.className = "op-wave";
    wave.textContent = WAVE_NAMES[op.waveform] ?? "?";

    // Mini envelope sparkline (4 segments).
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 60 26");
    const pts = [op.level1, op.level2, op.level3, op.level4]
      .map((lv, k) => `${4 + k * 17.3},${24 - (lv / 99) * 21}`)
      .join(" ");
    const poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
    poly.setAttribute("points", pts);
    svg.appendChild(poly);

    const btns = document.createElement("div");
    btns.className = "op-card-btns";
    const mkBtn = (label, title, on, fn) => {
      const b = document.createElement("button");
      b.textContent = label;
      b.title = title;
      if (on) b.classList.add("on");
      b.addEventListener("click", (e) => { e.stopPropagation(); fn(); });
      btns.appendChild(b);
    };
    mkBtn("M", "Mute (stash levels)", state.mute[i], () => toggleMute(i));
    mkBtn("S", "Solo (mute all others)", state.solo === i, () => toggleSolo(i));
    mkBtn("⧉", "Copy operator", false, copyOp);
    mkBtn("⎘", "Paste operator", false, pasteOp);

    card.append(head, freq, wave, svg, btns);
    card.addEventListener("click", () => { state.selOp = i; render(); });
    card.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); state.selOp = i; render(); }
    });
    host.appendChild(card);
  });
}

/* Mute / solo / copy / paste — levels are stashed locally and zeroed on the
 * server (mirrors the TUI's Shift+M behaviour). */
function readLevels(i) {
  const op = currentPatch()?.operators[i];
  return op ? [op.level1, op.level2, op.level3, op.level4] : [0, 0, 0, 0];
}
function setLevels(i, levels) {
  for (let k = 0; k < 4; k++) {
    queueSet(`op:${i}:level${k + 1}`, () => postOperator(i, 7 + k, levels[k]));
  }
}
function restoreLevels(i) {
  setLevels(i, state.stash[i] ?? readLevels(i));
  state.mute[i] = false;
  state.stash[i] = null;
}
function toggleMute(i) {
  if (state.mute[i]) restoreLevels(i);
  else {
    state.stash[i] = readLevels(i);
    setLevels(i, [0, 0, 0, 0]);
    state.mute[i] = true;
  }
  render();
}
function toggleSolo(i) {
  if (state.solo === i) {
    for (let j = 0; j < 6; j++) if (state.mute[j]) restoreLevels(j);
    state.solo = -1;
  } else {
    for (let j = 0; j < 6; j++) {
      if (j === i) {
        if (state.mute[j]) restoreLevels(j);
      } else if (!state.mute[j]) {
        state.stash[j] = readLevels(j);
        setLevels(j, [0, 0, 0, 0]);
        state.mute[j] = true;
      }
    }
    state.solo = i;
  }
  render();
}
function copyOp() {
  const p = currentPatch();
  if (!p) return;
  // Fixed frequency must stay integral: /api/operator takes an i32 value.
  state.copied = OP_KEYS.map((k) => {
    const v = p.operators[state.selOp][k];
    return k === "fixed_freq_hz" ? Math.round(v ?? 0) : v;
  });
  flash(`OP${state.selOp + 1} copied`);
}
function pasteOp() {
  if (!state.copied) { flash("nothing copied"); return; }
  const op = state.selOp;
  OP_KEYS.forEach((_k, f) => {
    queueSet(`op:${op}:${f}`, () => postOperator(op, f, state.copied[f]));
  });
  flash(`pasted onto OP${op + 1}`);
}

/* ── interactive ADSR envelope (SVG, rAF-throttled POSTs) ───────────────── */
const ENV = { W: 640, H: 180, L: 46, R: 620, T: 14, B: 152 };
let envDragState = null;

function envY(level) { return ENV.B - (level / 99) * (ENV.B - ENV.T); }

function buildEnvSvg() {
  const svg = $("env-svg");
  const { L, R, T, B } = ENV;
  let out = "";
  for (const lv of [0, 33, 66, 99]) {
    const y = envY(lv);
    out += `<line class="env-grid" x1="${L}" y1="${y}" x2="${R}" y2="${y}"/>`;
    out += `<text class="env-readout" x="${L - 8}" y="${y + 3}" text-anchor="end">${lv}</text>`;
  }
  out += `<path id="env-fill" class="env-fill" d=""/>`;
  out += `<path id="env-curve" class="env-curve" d=""/>`;
  for (let i = 1; i <= 4; i++) {
    out += `<circle id="env-pt-${i}" class="env-point" cx="0" cy="0" r="6" data-pt="${i}"/>`;
    out += `<text id="env-lb-${i}" class="env-point-label" x="0" y="0">${i}</text>`;
  }
  out += `<text id="env-readout" class="env-readout" x="${R}" y="${B + 20}" text-anchor="end"></text>`;
  svg.innerHTML = out;

  for (let i = 1; i <= 4; i++) {
    const pt = $(`env-pt-${i}`);
    pt.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      pt.setPointerCapture(e.pointerId);
      const p = currentPatch();
      if (!p) return;
      const op = p.operators[state.selOp];
      envDragState = {
        op: state.selOp,
        rates: [op.rate1, op.rate2, op.rate3, op.rate4],
        levels: [op.level1, op.level2, op.level3, op.level4],
      };
      const move = (ev) => {
        if (!envDragState || envDragState.op !== state.selOp) return;
        const r = svg.getBoundingClientRect();
        const sx = ((ev.clientX - r.left) / r.width) * ENV.W;
        const sy = ((ev.clientY - r.top) / r.height) * ENV.H;
        const k = i - 1;
        envDragState.rates[k] = clamp(Math.round(((sx - ENV.L) / (ENV.R - ENV.L)) * 99), 0, 99);
        envDragState.levels[k] = clamp(Math.round(((ENV.B - sy) / (ENV.B - ENV.T)) * 99), 0, 99);
        // rAF-throttled POSTs keep the audio stream glitch-free. Snapshot
        // the values now: pointerup nulls envDragState, and a queued
        // closure may not flush until after that.
        const rate = envDragState.rates[k];
        const level = envDragState.levels[k];
        queueSet(`op:${state.selOp}:rate${i}`, () => postOperator(state.selOp, 3 + k, rate));
        queueSet(`op:${state.selOp}:level${i}`, () => postOperator(state.selOp, 7 + k, level));
        // renderEnv expects the full state snapshot (it reads s.patch);
        // passing the bare patch would make it bail and freeze the drag.
        renderEnv(state.last);
      };
      const up = () => {
        envDragState = null;
        pt.removeEventListener("pointermove", move);
        pt.removeEventListener("pointerup", up);
        pt.removeEventListener("pointercancel", up);
      };
      pt.addEventListener("pointermove", move);
      pt.addEventListener("pointerup", up);
      pt.addEventListener("pointercancel", up);
    });
  }
}

function renderEnv(s) {
  const p = s.patch;
  $("env-op-label").textContent = `OP${state.selOp + 1}`;
  if (!p) return;
  const op = p.operators[state.selOp];
  if (!op) return;
  const drag = envDragState && envDragState.op === state.selOp ? envDragState : null;
  const rates = drag ? drag.rates : [op.rate1, op.rate2, op.rate3, op.rate4];
  const levels = drag ? drag.levels : [op.level1, op.level2, op.level3, op.level4];

  // Points: start (0, L4) → (T1,L1) → (T2,L2) → (T3,L3) → (T4,L4); x = rate.
  const xs = [];
  let prevX = ENV.L;
  for (const r of rates) {
    let x = ENV.L + (r / 99) * (ENV.R - ENV.L);
    if (x < prevX + 6) x = prevX + 6;
    xs.push(x);
    prevX = x;
  }
  const ys = levels.map(envY);
  let d = `M ${ENV.L} ${envY(levels[3])}`;
  for (let i = 0; i < 4; i++) d += ` L ${xs[i].toFixed(1)} ${ys[i].toFixed(1)}`;
  d += ` L ${ENV.R} ${ys[3].toFixed(1)}`;
  $("env-curve").setAttribute("d", d);
  $("env-fill").setAttribute("d", `${d} L ${ENV.R} ${ENV.B} L ${ENV.L} ${ENV.B} Z`);
  for (let i = 1; i <= 4; i++) {
    const pt = $(`env-pt-${i}`);
    pt.setAttribute("cx", xs[i - 1].toFixed(1));
    pt.setAttribute("cy", ys[i - 1].toFixed(1));
    const lb = $(`env-lb-${i}`);
    lb.setAttribute("x", xs[i - 1].toFixed(1));
    lb.setAttribute("y", (ys[i - 1] - 10).toFixed(1));
  }
  $("env-readout").textContent =
    `A ${rates[0]} · D ${rates[1]} · S ${rates[2]} · R ${rates[3]}`
    + `   L ${levels[0]}/${levels[1]}/${levels[2]}/${levels[3]}`;
}

/* ── parameter inspector ────────────────────────────────────────────────── */
const opControls = [];   // selected-operator view
const matrixCells = [];  // 6-op matrix view

function waveformOptions() {
  const groups = [
    ["Blank", [0]],
    ["Sine", [1]],
    ["Harmonic Sines", Array.from({ length: 31 }, (_, k) => k + 2)],
    ["Saw", [33]],
    ["Square", [34]],
    ["Pulse 25%", [35]],
  ];
  return groups.map(([name, vals]) => {
    const og = document.createElement("optgroup");
    og.label = name;
    for (const v of vals) {
      const opt = document.createElement("option");
      opt.value = String(v);
      opt.textContent = `${v} · ${WAVE_NAMES[v]}`;
      og.appendChild(opt);
    }
    return og;
  });
}

function buildInspector() {
  const grid = $("insp-op");

  const card = (title, cls = "") => {
    const c = document.createElement("div");
    c.className = "insp-card" + (cls ? ` ${cls}` : "");
    const h = document.createElement("h4");
    h.textContent = title;
    c.appendChild(h);
    grid.appendChild(c);
    return c;
  };

  const addOpParam = (host, label, field, opts = {}) => {
    const [ _lab, lo, hi ] = OP_FIELDS[field];
    const p = paramRow(label, lo, hi, opts);
    host.appendChild(p.row);
    const c = {
      key: `op:${state.selOp}:${field}`,
      range: p.range, num: p.num, badge: p.badge, fmt: opts.fmt,
      get: () => {
        const patch = currentPatch();
        const op = patch?.operators[state.selOp];
        return op ? op[OP_KEYS[field]] : INIT_OP[OP_KEYS[field]];
      },
    };
    opControls.push({ ...c, field });
    // The freshness key must follow the selected operator: bindParamControl
    // gets a key function, renderInspector rewrites c.field's key on sync.
    bindParamControl(p.range, p.num, {
      key: () => `op:${state.selOp}:${field}`,
      lo, hi, def: INIT_OP[OP_KEYS[field]],
      get: c.get, badge: c.badge, fmt: opts.fmt,
      set: (v) => postOperator(state.selOp, field, v),
    });
    return p;
  };

  /* Card 1 — Oscillator, Pitch & Output */
  const c1 = card("Oscillator · Pitch · Output");
  addOpParam(c1, "Freq Coarse", 0);
  addOpParam(c1, "Freq Fine", 1);
  addOpParam(c1, "Detune", 2);
  addOpParam(c1, "Output Level", 20);
  addOpParam(c1, "Fixed Freq", 21, {
    badge: true, badgeClass: "kls-note",
    fmt: (v) => (v <= 0 ? "ratio" : `${v} Hz`),
  });
  {
    const row = document.createElement("div");
    row.className = "param-row";
    const lab = document.createElement("label");
    lab.textContent = "Waveform";
    const sel = document.createElement("select");
    for (const og of waveformOptions()) sel.appendChild(og);
    row.append(lab, sel);
    c1.appendChild(row);
    sel.addEventListener("change", () => {
      const v = Number(sel.value);
      touch(`op:${state.selOp}:13`);
      postOperator(state.selOp, 13, v).catch(console.error);
    });
    opWaveSelects.push(sel);
  }

  /* Card 2 — Envelope Rates & Levels */
  const c2 = card("Envelope Rates & Levels");
  for (let f = 3; f <= 6; f++) addOpParam(c2, OP_FIELDS[f][0], f);
  for (let f = 7; f <= 10; f++) addOpParam(c2, OP_FIELDS[f][0], f);

  /* Card 3 — Dynamics & LFO Sensitivity */
  const c3 = card("Dynamics & LFO Sensitivity");
  addOpParam(c3, "Velocity", 11);
  addOpParam(c3, "Ams · LFO", 12);
  addOpParam(c3, "Rate Scaling", 14);

  /* Card 4 — Keyboard Level Scaling (KLS) */
  const c4 = card("Keyboard Level Scaling", "kls");
  const bp = addOpParam(c4, "KLS Breakpoint", 15, {
    badge: true, badgeClass: "kls-note",
    fmt: (v) => noteName(clamp(v, 0, 99) + 17),
  });
  addOpParam(c4, "L Depth", 16);
  addOpParam(c4, "R Depth", 17);
  for (const [field, label] of [[18, "L Curve"], [19, "R Curve"]]) {
    const row = document.createElement("div");
    row.className = "param-row";
    const lab = document.createElement("label");
    lab.textContent = label;
    const sel = document.createElement("select");
    KLS_CURVES.forEach((name, k) => {
      const opt = document.createElement("option");
      opt.value = String(k);
      opt.textContent = name;
      sel.appendChild(opt);
    });
    row.append(lab, sel);
    c4.appendChild(row);
    sel.addEventListener("change", () => {
      touch(`op:${state.selOp}:${field}`);
      postOperator(state.selOp, field, Number(sel.value)).catch(console.error);
    });
    klsCurveSelects.push(sel);
  }
}
const opWaveSelects = [];
const klsCurveSelects = [];

function renderInspector(s) {
  const p = s.patch;
  if (!p) return;
  for (const c of opControls) {
    c.key = `op:${state.selOp}:${c.field}`;
    syncParam(c);
  }
  const op = p.operators[state.selOp];
  if (op) {
    for (const sel of opWaveSelects) {
      if (!isFresh(`op:${state.selOp}:13`)) sel.value = String(op.waveform);
    }
    for (let k = 0; k < klsCurveSelects.length; k++) {
      const field = 18 + k;
      if (!isFresh(`op:${state.selOp}:${field}`)) {
        klsCurveSelects[k].value = String(op[OP_KEYS[field]]);
      }
    }
  }
  renderMatrix(p);
}

/* ── 6-operator matrix view ─────────────────────────────────────────────── */
const MATRIX_ROWS = [0, 1, 13, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 20]; // field indices

function buildMatrix() {
  const host = $("insp-matrix");
  const table = document.createElement("table");
  let html = "<thead><tr><th></th>";
  for (let i = 0; i < 6; i++) {
    html += `<th data-op-head="${i}">OP${i + 1}</th>`;
  }
  html += "</tr></thead><tbody>";
  for (const f of MATRIX_ROWS) {
    html += `<tr><td class="row-label">${OP_FIELDS[f][0]}</td>`;
    for (let i = 0; i < 6; i++) html += `<td data-cell="${i}:${f}"></td>`;
    html += "</tr>";
  }
  html += "</tbody>";
  table.innerHTML = html;
  host.appendChild(table);

  for (const f of MATRIX_ROWS) {
    for (let i = 0; i < 6; i++) {
      const td = table.querySelector(`td[data-cell="${i}:${f}"]`);
      let input;
      if (f === 13) {
        input = document.createElement("select");
        // Option values must be the numeric waveform index (0..=35): the
        // change handler posts Number(input.value), and renderMatrix syncs
        // the select by assigning the numeric index to .value.
        WAVE_NAMES.forEach((w, idx) => {
          const opt = document.createElement("option");
          opt.value = String(idx);
          opt.textContent = `${idx} · ${w}`;
          input.appendChild(opt);
        });
        input.addEventListener("change", () => {
          touch(`op:${i}:13`);
          postOperator(i, 13, Number(input.value)).catch(console.error);
        });
      } else {
        input = document.createElement("input");
        input.type = "number";
        input.min = OP_FIELDS[f][1];
        input.max = OP_FIELDS[f][2];
        input.step = 1;
        input.addEventListener("change", () => {
          const v = clamp(Math.round(Number(input.value)), OP_FIELDS[f][1], OP_FIELDS[f][2]);
          input.value = v;
          touch(`op:${i}:${f}`);
          postOperator(i, f, v).catch(console.error);
        });
      }
      td.appendChild(input);
      matrixCells.push({ input, op: i, field: f });
    }
  }
}

function renderMatrix(p) {
  if (!p || $("insp-matrix").hidden) return;
  const carriers = carriersOf(p.algorithm ?? 0);
  document.querySelectorAll("#insp-matrix th[data-op-head]").forEach((th) => {
    const i = Number(th.dataset.opHead);
    th.className = ((carriers >> i) & 1) ? "carrier" : "mod";
  });
  for (const c of matrixCells) {
    const op = p.operators[c.op];
    if (!op) continue;
    if (isFresh(`op:${c.op}:${c.field}`)) continue;
    const v = op[OP_KEYS[c.field]];
    if (String(c.input.value) !== String(v)) c.input.value = v;
  }
}

/* ── top bar: title, groups, presets, volume, telemetry ─────────────────── */
function buildGroupBar() {
  const bar = $("group-bar");
  bar.innerHTML = "";
  const mk = (label, value, title) => {
    const b = document.createElement("button");
    b.textContent = label;
    b.dataset.group = value === null ? "" : value;
    b.title = title;
    b.setAttribute("role", "tab");
    b.addEventListener("click", () => { state.group = value; render(); });
    bar.appendChild(b);
  };
  mk("ALL", null, "All instrument groups");
  for (const g of GROUPS) mk(g.toUpperCase(), g, `Show ${g} instruments`);
}

function renderGroups(s) {
  const counts = {};
  for (const pr of s.presets ?? []) counts[pr.group] = (counts[pr.group] ?? 0) + 1;
  for (const b of $("group-bar").children) {
    const g = b.dataset.group || null;
    const active = (state.group ?? null) === g;
    b.classList.toggle("active", active);
    b.setAttribute("aria-selected", String(active));
    b.textContent = g === null ? `ALL ${s.presets?.length ?? 0}` : `${g.toUpperCase()} ${counts[g] ?? 0}`;
  }
}

function filteredPresets(s) {
  if (!s || !s.presets) return [];
  let list = state.group == null ? s.presets : s.presets.filter((p) => p.group === state.group);
  if (state.query) {
    const q = state.query.toLowerCase();
    list = list.filter((p) => p.name.toLowerCase().includes(q));
  }
  return list;
}

function renderPresetSelect(s) {
  const sel = $("preset-select");
  const list = filteredPresets(s);
  const key = `${state.group ?? "all"}|${state.query}|${list.map((p) => p.index + ":" + p.name).join("|")}`;
  if (key !== state.presetsKey) {
    state.presetsKey = key;
    sel.innerHTML = "";
    for (const p of list) {
      const opt = document.createElement("option");
      opt.value = String(p.index);
      opt.textContent = `${String(p.index + 1).padStart(3, " ")} · ${p.name}`;
      sel.appendChild(opt);
    }
    if (!list.length) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "no match";
      sel.appendChild(opt);
    }
  }
  if (s.preset_index != null && list.some((p) => p.index === s.preset_index)) {
    sel.value = String(s.preset_index);
  }
  // Otherwise leave whatever the options show (the current patch may simply
  // not be in the filtered list — e.g. while a search is active).
}

function cyclePreset(dir) {
  const s = state.last;
  const list = filteredPresets(s);
  if (!list.length) return;
  const pos = s.preset_index == null ? -1 : list.findIndex((p) => p.index === s.preset_index);
  const next = list[(pos + dir + list.length) % list.length] ?? list[0];
  api("/api/preset", { index: next.index }).catch(console.error).then(() => refresh().then(render));
}

function cycleGroup(dir) {
  const n = GROUPS.length;
  const cur = state.group == null ? -1 : GROUPS.indexOf(state.group);
  const next = cur < 0 ? (dir > 0 ? 0 : n - 1) : (cur + dir + n) % n;
  state.group = GROUPS[next];
  render();
}

/* flash message (telemetry pill doubles as status line) */
let flashMsg = null;
let flashUntil = 0;
function flash(msg) {
  flashMsg = msg;
  flashUntil = Date.now() + 2500;
}

function renderTopbar(s) {
  const p = s.patch;
  const title = $("patch-title");
  if (document.activeElement !== title && p) title.value = p.name ?? "";

  renderGroups(s);
  renderPresetSelect(s);

  // Master volume.
  if (!isFresh("patch:volume")) {
    $("volume").value = p?.volume ?? INIT_PATCH.volume;
    $("volume-val").textContent = String(p?.volume ?? INIT_PATCH.volume);
  }

  // Telemetry pills: voices, MIDI event LED, audio device / sample rate.
  const voices = s.voices ?? 0;
  $("pill-voices").textContent = `${voices} voice${voices === 1 ? "" : "s"}`;
  const eventActive = s.last_at != null && Date.now() / 1000 - s.last_at < 2;
  const pillEvent = $("pill-event");
  pillEvent.textContent = Date.now() < flashUntil && flashMsg ? flashMsg : (s.last_event || "○ ready");
  pillEvent.classList.toggle("on", Boolean(eventActive) || (Date.now() < flashUntil && Boolean(flashMsg)));
  const pillDevice = $("pill-device");
  const device = s.device || "";
  const hz = /(\d+(?:\.\d+)?)\s*Hz/i.exec(device)?.[1];
  pillDevice.textContent = hz ? `${(Number(hz) / 1000).toFixed(1)} kHz` : "no audio";
  pillDevice.title = device || "audio device unavailable";
  $("panic").classList.toggle("hot", voices > 0);
}

/* ── bottom dock: wheels, sustain, keyboard ─────────────────────────────── */
function bindWheel(el, thumb, valEl, opts) {
  // opts: { lo, hi, spring, path, key, fmt }
  let dragging = false;
  const paint = (v) => {
    const frac = (v - opts.lo) / (opts.hi - opts.lo);
    thumb.style.top = `${92 - frac * 84}%`;
    valEl.textContent = opts.fmt(v);
  };
  const valueAt = (e) => {
    const r = el.getBoundingClientRect();
    const frac = clamp(1 - (e.clientY - r.top) / r.height, 0, 1);
    return opts.lo + frac * (opts.hi - opts.lo);
  };
  const send = (v) => {
    queueSet(opts.key, () => api(opts.path, opts.body(v)));
  };
  el.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    dragging = true;
    el.setPointerCapture(e.pointerId);
    if (opts.spring) thumb.classList.remove("spring");
    const v = valueAt(e);
    paint(v);
    send(v);
  });
  el.addEventListener("pointermove", (e) => {
    if (!dragging) return;
    const v = valueAt(e);
    paint(v);
    send(v);
  });
  const release = () => {
    if (!dragging) return;
    dragging = false;
    if (opts.spring) {
      thumb.classList.add("spring");
      paint(0);
      send(0);
    }
  };
  el.addEventListener("pointerup", release);
  el.addEventListener("pointercancel", release);
  paint(opts.lo + (opts.hi - opts.lo) * (opts.spring ? 0.5 : 0));
}

function bindDock() {
  bindWheel($("bend-wheel"), $("bend-thumb"), $("bend-val"), {
    lo: -2, hi: 2, spring: true, path: "/api/bend", key: "wheel:bend",
    fmt: (v) => `${v >= 0 ? "+" : ""}${v.toFixed(1)}`,
    body: (v) => ({ semitones: v }),
  });
  bindWheel($("mod-wheel"), $("mod-thumb"), $("mod-val"), {
    lo: 0, hi: 1, spring: false, path: "/api/mod-wheel", key: "wheel:mod",
    fmt: (v) => String(Math.round(v * 127)),
    body: (v) => ({ value: v }),
  });

  $("sustain").addEventListener("click", toggleSustain);

  $("oct-down").addEventListener("click", () => shiftOctave(-12));
  $("oct-up").addEventListener("click", () => shiftOctave(12));

  buildKeyboard();
  bindKeyboardPointer();
}

function toggleSustain() {
  state.sustain = !state.sustain;
  $("sustain").classList.toggle("on", state.sustain);
  api("/api/sustain", { down: state.sustain }).catch(console.error);
}

function shiftOctave(delta) {
  state.kbdBase = clamp(state.kbdBase + delta, 12, 84);
  buildKeyboard();
}

/* 2-octave keyboard: 14 white + 10 black keys over [kbdBase, kbdBase+23]. */
const WHITE_OFFSETS = [0, 2, 4, 5, 7, 9, 11, 12, 14, 16, 17, 19, 21, 23];
const BLACK_OFFSETS = [1, 3, 6, 8, 10, 13, 15, 18, 20, 22];
/* White-key boundary each black key sits on: E–F and B–C have no black key
 * between them, so the boundary index skips (C# after white 0, D# after
 * white 1, F# after white 3, ...). */
const BLACK_POS = [1, 2, 4, 5, 6, 8, 9, 11, 12, 13];

function buildKeyboard() {
  const kb = $("keyboard");
  kb.innerHTML = "";
  const base = state.kbdBase;
  WHITE_OFFSETS.forEach((off, i) => {
    const note = base + off;
    const key = document.createElement("div");
    key.className = "key";
    key.tabIndex = 0;
    key.dataset.note = String(note);
    const label = document.createElement("span");
    label.className = "key-name";
    label.textContent = noteName(note);
    key.appendChild(label);
    kb.appendChild(key);
  });
  // Black keys live in an overlay matching the content box so their
  // percentage offsets align with the white-key gaps exactly.
  const layer = document.createElement("div");
  layer.className = "black-layer";
  BLACK_OFFSETS.forEach((off, wi) => {
    const note = base + off;
    const key = document.createElement("div");
    key.className = "key black";
    key.tabIndex = 0;
    key.dataset.note = String(note);
    key.style.left = `${(BLACK_POS[wi] / WHITE_OFFSETS.length) * 100}%`;
    layer.appendChild(key);
  });
  kb.appendChild(layer);
}

let pointerNote = null;

function velocityAt(e, keyEl) {
  const r = keyEl.getBoundingClientRect();
  const frac = clamp((e.clientY - r.top) / r.height, 0, 1);
  return Math.round(45 + 82 * frac); // top = soft 45, bottom = hard 127
}

function keyElFor(clientX, clientY) {
  const el = document.elementFromPoint(clientX, clientY);
  const key = el && el.closest ? el.closest("#keyboard .key") : null;
  return key ? Number(key.dataset.note) : null;
}

function setActiveNote(note, on) {
  const el = document.querySelector(`#keyboard .key[data-note="${note}"]`);
  if (el) el.classList.toggle("active", on);
}

function bindKeyboardPointer() {
  const kb = $("keyboard");
  kb.addEventListener("pointerdown", (e) => {
    const key = e.target.closest(".key");
    if (!key) return;
    e.preventDefault();
    kb.setPointerCapture(e.pointerId);
    pointerNote = Number(key.dataset.note);
    noteOn(pointerNote, velocityAt(e, key));
    setActiveNote(pointerNote, true);
  });
  kb.addEventListener("pointermove", (e) => {
    if (pointerNote == null) return;
    const note = keyElFor(e.clientX, e.clientY);
    if (note === pointerNote) return;
    if (pointerNote != null) {
      setActiveNote(pointerNote, false);
      noteOff(pointerNote);
    }
    pointerNote = note;
    if (note != null) {
      const el = document.querySelector(`#keyboard .key[data-note="${note}"]`);
      noteOn(note, el ? velocityAt(e, el) : 100);
      setActiveNote(note, true);
    }
  });
  const release = () => {
    if (pointerNote != null) {
      setActiveNote(pointerNote, false);
      noteOff(pointerNote);
      pointerNote = null;
    }
  };
  kb.addEventListener("pointerup", release);
  kb.addEventListener("pointercancel", release);
}

async function noteOn(note, velocity = 100) {
  state.pressedKeys.add(note);
  try { await api("/api/note", { note, velocity, on: true }); } catch (_) {}
}
async function noteOff(note) {
  state.pressedKeys.delete(note);
  try { await api("/api/note", { note, on: false }); } catch (_) {}
}

/* Stuck-note safety net: release everything when the window loses focus. */
function releaseHeldKeys() {
  const notes = [...state.pressedKeys];
  state.pressedKeys.clear();
  for (const n of notes) {
    setActiveNote(n, false);
    api("/api/note", { note: n, on: false }).catch(() => {});
  }
  for (const k of Object.keys(kbLatched)) delete kbLatched[k];
}
window.addEventListener("blur", releaseHeldKeys);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) releaseHeldKeys();
});

/* Panic: release every locally held note, cancel everything ringing on the
 * server and clear stuck key highlights. */
function panic() {
  releaseHeldKeys();
  api("/api/all-notes-off").catch(() => {});
  flash("panic: all notes off");
}

/* ── global hotkeys (layout-independent, e.code based) ───────────────────── */
function typingInField(e) {
  const t = e.target;
  return Boolean(t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable));
}

/* Escape layering: clear/blur the bank search first, then dismiss any open
 * modal/popover, otherwise panic (kill stuck notes + highlights). */
function handleEscape() {
  const search = $("preset-search");
  if (document.activeElement === search) {
    search.value = "";
    state.query = "";
    search.blur();
    render();
    return;
  }
  if (! $("modal-backdrop").hidden || ! $("load-popover").hidden) {
    closeModal();
    closeLoadPopover();
    return;
  }
  panic();
}

function keyAction(e) {
  if (typingInField(e)) return;
  // Never steal browser/OS chords (Ctrl/Meta/Alt held).
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.type === "keydown") {
    if (e.repeat) return; // key-repeat guard
    const code = e.code;
    // Digit row: jump straight to an operator.
    if (code >= "Digit1" && code <= "Digit6") {
      e.preventDefault();
      state.selOp = Number(code.slice(5)) - 1;
      render();
      return;
    }
    switch (code) {
      case "Space": e.preventDefault(); toggleSustain(); return;
      case "Enter": e.preventDefault(); api("/api/audition").catch(console.error); return;
      case "BracketLeft": e.preventDefault(); if (e.shiftKey) cycleGroup(-1); else cyclePreset(-1); return;
      case "BracketRight": e.preventDefault(); if (e.shiftKey) cycleGroup(1); else cyclePreset(1); return;
      case "Slash": e.preventDefault(); $("preset-search").focus(); return;
      case "KeyZ": e.preventDefault(); shiftOctave(-12); return;
      case "KeyX": e.preventDefault(); shiftOctave(12); return;
      case "Escape": handleEscape(); return;
      default: break;
    }
    // Chromatic playback row: A W S E D F T G Y H U J K = C .. C.
    const off = KEY_NOTE_CODES[code];
    if (off == null) return;
    e.preventDefault();
    const note = state.kbdBase + off;
    kbLatched[code] = note;
    noteOn(note, 100);
    setActiveNote(note, true);
  } else {
    const note = kbLatched[e.code];
    if (note == null) return;
    delete kbLatched[e.code];
    noteOff(note);
    setActiveNote(note, false);
  }
}

/* ── save modal + load popover ──────────────────────────────────────────── */
function openModal() {
  state.modalMode = "save";
  const p = currentPatch();
  $("modal-title").textContent = "SAVE PATCH";
  $("modal-input").value = (p?.name ?? "PATCH").toUpperCase().replace(/[^A-Z0-9_.-]+/g, "_");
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
  closeModal();
  api("/api/save", { name })
    .then((r) => flash(r.ok ? `saved ${name}` : "save failed"))
    .catch(() => flash("save failed"));
}

async function openLoadPopover() {
  const pop = $("load-popover");
  pop.hidden = false;
  const btn = $("load").getBoundingClientRect();
  pop.style.left = `${Math.min(btn.left, window.innerWidth - 280)}px`;
  pop.style.top = `${btn.bottom + 8}px`;
  const list = $("load-list");
  list.innerHTML = "";
  let names = [];
  try { names = (await getJson("/api/patches")).patches ?? []; } catch (_) {}
  if (!names.length) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = "no saved patches yet";
    list.appendChild(empty);
    return;
  }
  for (const name of names) {
    const b = document.createElement("button");
    b.textContent = name;
    b.addEventListener("click", () => {
      closeLoadPopover();
      api("/api/load", { name })
        .then((r) => { flash(r.ok ? `loaded ${r.name}` : "load failed"); return refresh(); })
        .then(render)
        .catch(() => flash("load failed"));
    });
    list.appendChild(b);
  }
}
function closeLoadPopover() { $("load-popover").hidden = true; }

/* ── wiring ─────────────────────────────────────────────────────────────── */
function wireTransport() {
  $("preset-prev").addEventListener("click", () => cyclePreset(-1));
  $("preset-next").addEventListener("click", () => cyclePreset(1));
  $("preset-select").addEventListener("change", (e) => {
    const index = Number(e.target.value);
    if (!Number.isInteger(index)) return;
    api("/api/preset", { index }).catch(console.error).then(() => refresh().then(render));
  });

  $("save").addEventListener("click", openModal);
  $("load").addEventListener("click", openLoadPopover);
  $("audition").addEventListener("click", () => api("/api/audition").catch(console.error));
  $("panic").addEventListener("click", panic);

  // Bank search: every keystroke rebuilds the <select> (group + substring).
  const search = $("preset-search");
  search.addEventListener("input", () => {
    state.query = search.value.trim();
    render();
  });
  // Escape inside the search clears and blurs it (the global handler never
  // sees it: typingInField() owns the key while the input is focused).
  search.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      search.value = "";
      state.query = "";
      search.blur();
      render();
    }
  });

  // Oscillator key-sync toggle.
  $("key-sync").addEventListener("click", () => {
    const p = currentPatch();
    const next = !(p?.osc_key_sync ?? INIT_PATCH.osc_key_sync);
    touch("patch:osc_key_sync");
    $("key-sync").classList.toggle("on", next);
    $("key-sync").setAttribute("aria-pressed", String(next));
    postPatch({ osc_key_sync: next }).catch(console.error);
  });

  // Patch title: Enter or blur renames.
  const title = $("patch-title");
  const commitTitle = () => {
    const name = title.value.trim();
    const p = currentPatch();
    if (!name || (p && name === p.name)) return;
    touch("patch:name");
    postPatch({ name }).then(() => refresh()).then(render).catch(console.error);
  };
  title.addEventListener("keydown", (e) => {
    if (e.key === "Enter") { e.preventDefault(); title.blur(); }
  });
  title.addEventListener("blur", commitTitle);

  // Master volume + feedback sliders (shared bindParamControl ergonomics).
  // The readout spans ride the badge channel so they track drag, wheel and
  // double-click reset live (the 250 ms poll only refreshes them when idle).
  bindParamControl($("volume"), null, {
    key: "patch:volume", lo: 0, hi: 99, def: INIT_PATCH.volume,
    badge: $("volume-val"), fmt: String,
    get: () => currentPatch()?.volume ?? INIT_PATCH.volume,
    set: (v) => postPatch({ volume: v }),
  });
  bindParamControl($("feedback"), null, {
    key: "patch:feedback", lo: 0, hi: 7, def: INIT_PATCH.feedback,
    badge: $("feedback-val"), fmt: String,
    get: () => currentPatch()?.feedback ?? INIT_PATCH.feedback,
    set: (v) => postPatch({ feedback: v }),
  });

  // Algorithm stepper.
  $("alg-prev").addEventListener("click", () => cycleAlgorithm(-1));
  $("alg-next").addEventListener("click", () => cycleAlgorithm(1));

  // Inspector tabs.
  $("tab-op").addEventListener("click", () => setTab("op"));
  $("tab-matrix").addEventListener("click", () => setTab("matrix"));

  // Modal.
  $("modal-ok").addEventListener("click", commitModal);
  $("modal-cancel").addEventListener("click", closeModal);
  $("modal-input").addEventListener("keydown", (e) => {
    if (e.key === "Enter") commitModal();
    if (e.key === "Escape") closeModal();
  });
  $("modal-backdrop").addEventListener("click", (e) => {
    if (e.target === e.currentTarget) closeModal();
  });
}

function cycleAlgorithm(delta) {
  const p = currentPatch();
  if (!p) return;
  const v = clamp((p.algorithm ?? 0) + delta, 0, 31);
  postPatch({ algorithm: v }).catch(console.error).then(() => refresh().then(render));
}

function setTab(which) {
  $("tab-op").classList.toggle("active", which === "op");
  $("tab-matrix").classList.toggle("active", which === "matrix");
  $("insp-op").hidden = which !== "op";
  $("insp-matrix").hidden = which !== "matrix";
  if (which === "matrix" && state.last?.patch) renderMatrix(state.last.patch);
}

/* ── render + init ──────────────────────────────────────────────────────── */
function render() {
  const s = state.last;
  if (!s) return;
  renderTopbar(s);
  renderAlg(s);
  renderLfo(s);
  renderFx();
  renderOpStrip(s);
  renderEnv(s);
  renderInspector(s);
}

async function main() {
  buildLfoPanel();
  buildFxPanel();
  buildEnvSvg();
  buildInspector();
  buildMatrix();
  buildGroupBar();
  bindDock();
  wireTransport();

  window.addEventListener("keydown", keyAction);
  window.addEventListener("keyup", keyAction);

  await refresh();
  render();
  setInterval(async () => { await refresh(); render(); }, 250);
}

main().catch((e) => console.error(e));