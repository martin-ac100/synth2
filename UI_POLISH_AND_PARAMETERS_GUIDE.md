# `UI_POLISH_AND_PARAMETERS_GUIDE.md`

## Overview & Current Gaps to Fix

1. **Waveform Clamp & Label Mismatch (`edit.rs`, `tui.rs`):** `patch.rs` and `operator.rs` support waveforms `0..=35` (`33 = saw`, `34 = square`, `35 = pulse 25%`), but `OP_FIELDS` in `edit.rs` still clamps `Waveform` to `32` and `tui.rs` (`waveform_name_of`) stops at `32`.
2. **Missing Endpoints for Modern UIs (`server.rs`):**
* `GET /api/patches` is missing, forcing the TUI and Web UI to guess saved filenames in `patches/` instead of listing them.
* Performance controllers (`Sustain` CC 64, `ModWheel` CC 1, `Bend`) exist on `Engine` (`engine.rs`) but have no HTTP endpoints for the Web UI / TUI.
* `/api/state` should expose `groups` and the full loaded bank (with each instrument's `group` and `index`) rather than only the 7 legacy `PRESETS`.


3. **TUI Ergonomics (`tui.rs`):**
* `draw_algorithm` displays a raw `6×6` dot matrix (`j→i`) instead of readable carrier/modulator chains.
* Mouse wheel scrolling (`ScrollUp`/`ScrollDown`) adjusts the currently selected editor field regardless of where the cursor is hovering.
* No visual value bars, no group-filtered bank browser modal, no saved-patch list in the Load modal, no patch rename, and no operator mute/copy/paste or QWERTY audition keys.


4. **Web UI (`web/index.html`, `web/style.css`, `web/app.js`):**
* Needs a cohesive studio layout with an interactive SVG algorithm block diagram (clickable operator nodes), a draggable 4-stage ADSR envelope graph, side-by-side 6-operator comparison + detailed inspector, group-filtered 128-patch browser, Pitch/Mod wheels, Sustain pedal, and a playable 2-octave QWERTY/pointer keyboard.



---

## Step 1 — Backend & Shared Parameter Sync (`edit.rs` & `server.rs`)

**Model:** Inkling2-mini / Qwen4

**Files:** `src/edit.rs`, `src/server.rs` (do **not** touch `audio.rs` or `engine.rs` hot paths)

### Instructions for OpenCode

1. **In `src/edit.rs`:**
* Update `OP_FIELDS` entry `13` (`"Waveform"`) max value from `32` to `35`: `("Waveform", 0, 35)`.
* If `OperatorPatch` in `src/dx7/patch.rs` already includes KRS/KLS fields (`rate_scaling`, `kls_breakpoint`, `kls_left_depth`, `kls_right_depth`, `kls_left_curve`, `kls_right_curve`), add them to `OP_FIELDS` (`14..=19`), `field_get`, and `field_set`:
* `14`: `("Rate Scaling", 0, 7)`
* `15`: `("KLS Break", 0, 99)`
* `16`: `("KLS L Depth", 0, 99)`
* `17`: `("KLS R Depth", 0, 99)`
* `18`: `("KLS L Curve", 0, 3)`
* `19`: `("KLS R Curve", 0, 3)`
*(If those fields are not yet in `patch.rs`, keep `OP_FIELDS` at 14 entries and only update `Waveform` max to `35`.)*


* Update the `field_clamped_to_range` test to verify `Waveform` clamps at `35`.


2. **In `src/server.rs`:**
* Update `operator_field_index` to accept `"rate_scaling"`, `"kls_breakpoint"`, `"kls_left_depth"`, `"kls_right_depth"`, `"kls_left_curve"`, and `"kls_right_curve"` (if present in `OP_FIELDS`).
* Add **`GET /api/patches`**: reads `state.patches_dir` (`patches/`), collects all `*.json` stems sorted alphabetically, and returns `{ "ok": true, "patches": ["BASS_1", "MY_LEAD", ...] }` (returning an empty array if the directory does not exist yet).
* Add performance control endpoints (locking `state.engine` briefly, never across `.await`):
* **`POST /api/sustain`** (`{ "down": bool }`) → calls `eng.set_sustain(body.down)`.
* **`POST /api/mod-wheel`** (`{ "value": f32 }`) → calls `eng.set_mod_wheel(body.value)`.
* **`POST /api/bend`** (`{ "semitones": f32 }`) → calls `eng.set_bend(body.semitones)`.


* In `AppState::state_json()`, include `"groups": crate::dx7::GROUPS` and include `"group": p.group` on every entry in `"presets"` (using the active bank if `AppState` holds one, or `PRESETS` otherwise).


3. Run `cargo test --workspace` and verify all existing and new API routes pass.

---

## Step 2 — Polished TUI Control Surface (`tui.rs` & `client.rs`)

**Model:** Inkling2-mini

**Files:** `src/client.rs`, `src/tui.rs`

### Instructions for OpenCode

1. **In `src/client.rs`:**
* Add helper methods:
* `pub fn patches(&self) -> Vec<String>` (`GET /api/patches`)
* `pub fn sustain(&self, down: bool) -> Option<Value>` (`POST /api/sustain`)
* `pub fn mod_wheel(&self, value: f32) -> Option<Value>` (`POST /api/mod-wheel`)
* `pub fn bend(&self, semitones: f32) -> Option<Value>` (`POST /api/bend`)




2. **In `src/tui.rs` — Visual Polish:**
* **Fix `waveform_name_of` (`0..=35`):** Extend `NAMES` to 36 entries where `33 => "saw"`, `34 => "square"`, `35 => "pulse 25%"`.
* **Add `kls_note_name(bp: u8) -> String`:** Format KLS breakpoint `0..=99` as MIDI note name `note_name((bp.min(99) + 21).min(127))` (e.g., `39 -> "C4"`, `51 -> "C5"`) and curves `0..=3` as `["-LIN", "-EXP", "+EXP", "+LIN"]` in `field_hint`.
* **Inline Parameter Gauges (`draw_editor` & `draw_voice_lfo`):**
* Render an 8-cell bar next to every numeric value:
* Unipolar (`lo == 0`): filled proportion `(val as f32 / hi as f32 * 8.0).round()` using `'█'` and `'░'`.
* Bipolar (`lo < 0`, e.g. `Detune -7..+7`): 7-cell centered track `───●───` showing negative/center/positive offset at a glance.




* **Readable Algorithm Topology (`draw_algorithm`):**
* Below the `01/32 · fb X` header, render **human-readable signal chains** instead of a raw `6×6` dot grid:
* For each carrier `c` (`0..6` where `alg.carriers[c]`): trace upstream modulators via `alg.mod_matrix` and render chains like `CAR 1 ← 2 ← 3 [FB]` (marking `fb_src` with `↺` and cross-feedback `fb_src→fb_dst` explicitly).
* Render a compact 1-line summary at the bottom of the panel: `Carriers: 1, 3 | FB: OP6→OP6`.






3. **In `src/tui.rs` — Parameter Ergonomics & Workflow Shortcuts:**
* **Hover-Aware Mouse Wheel (`handle_mouse`):**
* Check `layout.ops`, `layout.alg`, `layout.lfo`, and `layout.edit` against `(event.column, event.row)`:
* Over `ops`: scroll cycles `sel_op` (`0..=5`) and exits `lfo_mode`.
* Over `alg`: scroll steps `algorithm` (`-1` / `+1`).
* Over `lfo`: scroll selects the hovered LFO row (if clicked) or adjusts `sel_lfo`.
* Over `edit`: scroll adjusts `sel_field` / `sel_lfo` (with `Shift` = `±5`, normal = `±1`).




* **Fast Section Jumps & Operator Utilities:**
* `e`: jump `sel_field` directly to `Rate 1 · A` (`3`); pressing `e` again toggles to `Level 1` (`7`).
* `t`: jump `sel_field` directly to `Freq Coarse` (`0`).
* `c` / `v`: copy current `OperatorPatch` into `app.copied_op: Option<OperatorPatch>` and paste onto `sel_op` (syncing all fields to server).
* `m`: toggle mute on `sel_op` (stash its `(level1..level4)` in `app.muted_levels: [Option<[u8; 4]>; 6]` and zero them on the server, or restore them on unmute; show `[MUTE]` badge in `draw_operators`).
* `n`: open `Prompt::Rename { input }` to edit `patch.name` (`POST /api/patch`).
* `Space`: toggle sustain pedal (`app.sustain = !app.sustain`, calls `client.sustain(app.sustain)` and displays `SUSTAIN` badge in header).
* `!`: panic (`client.all_notes_off()`).
* **QWERTY Audition Row (`z x c v b n m`):** Trigger C4–B4 audition notes (`client.note(midi, 100, true)` + brief release or toggle) so users can test edits directly from the terminal.


* **Interactive Bank Browser (`b`) & Saved Patch Picker (`o`):**
* `b`: opens `Prompt::Bank { group_idx: usize, cursor: usize, filter: String }` showing group tabs (`ALL | PIANO | E.PIANO | ORGAN | STRINGS | SYNTH`), scrollable filtered list, `↑/↓` navigation, `←/→` group switch, `r` to audition highlighted patch, and `Enter` to load.
* `o`: fetches `client.patches()` into `Prompt::Load { input, files, cursor }` so users can either pick from existing `patches/*.json` files with `↑/↓` or type a filter.




4. Run `cargo test --workspace` and add unit tests for `kls_note_name`, hover-aware wheel routing, operator copy/paste, and bank browser filtering.

---

## Step 3 — Studio Web UI Redesign (`web/index.html`, `web/style.css`, `web/app.js`)

**Model:** Inkling2-mini / Qwen4

**Files:** `web/index.html`, `web/style.css`, `web/app.js` (zero external CDN dependencies; works completely offline)

### Instructions for OpenCode

Build a clean, dark hardware-inspired DX7 studio interface (`#11131a` chassis, `#191c26` panels, `#22d3ee` cyan carrier accents, `#f472b6` magenta modulator accents, `#fbbf24` amber feedback/active badges) with the following layout and interactions:

1. **Top Transport & Bank Bar (`<header>`):**
* **Patch Title:** Editable text input synced to `patch.name` (`Enter` or blur sends `POST /api/patch`).
* **Group Filter Pills:** `All`, `Piano`, `E.Piano`, `Organ`, `Strings`, `Synth` (filters the instrument dropdown).
* **Instrument Selector:** `<select>` populated from `/api/state` (`presets` / bank) + `◀` / `▶` prev/next buttons (`POST /api/preset`).
* **User Patch Actions:** `Save` (prompts name, calls `POST /api/save`), `Load` (popover populated from `GET /api/patches`, calls `POST /api/load`), `Audition` (`POST /api/audition`), `Panic` (`POST /api/all-notes-off`, highlighted red when `voices > 0`).
* **Master Volume Slider (`0..99`)** + live **Telemetry Pill** (active voices, MIDI event LED, audio device sample rate).


2. **Left Column — Interactive Algorithm Diagram & Global/LFO Controls:**
* **Algorithm Visualizer (`<svg>`):**
* Stepper `◀ 01/32 ▶` + `Feedback (0..7)` slider.
* Dynamically lay out the 6 operator boxes (`OP1`–`OP6`) in topological rows (modulators above carriers) using `state.patch.algorithm`:
* Color carriers with a cyan border + bottom output bus line; color modulators with slate/magenta borders; draw a curved amber feedback loop from `fb_src` to `fb_dst`.
* **Clicking any operator node** in the SVG selects that operator (`selOp`) in the editor; double-clicking toggles mute.




* **Global LFO Panel:**
* Waveform selector buttons (`Tri`, `Saw↓`, `Saw↑`, `Square`, `Sine`, `S&H`).
* Sliders + numeric inputs for `Speed (0..99)` (with live `Hz` badge), `Delay (0..99)` (with `s` badge), `AMD (0..99)`, and `PMD (0..99)` (`POST /api/lfo`).




3. **Right Workspace — 6-Operator Strip, Interactive ADSR Graph & Full Parameter Inspector:**
* **6-Operator Quick Strip:**
* 6 cards (`OP1`–`OP6`) showing role (`CAR` / `MOD`), effective frequency ratio (`×1.00`, `×3.50`, or fixed Hz), waveform name, mini SVG envelope sparkline, and `M` (Mute) / `S` (Solo) / `Copy` / `Paste` buttons.


* **Interactive 4-Stage Envelope Canvas (`<svg>` or `<canvas>`):**
* Plots `(0, L4) → (T1, L1) → (T2, L2) → (T3, L3) → (T4, L4)` for the selected operator (`selOp`).
* **Direct manipulation:** Dragging control points `1, 2, 3, 4` horizontally adjusts `Rate 1..4` (`0..99`) and vertically adjusts `Level 1..4` (`0..99`), throttling `POST /api/operator` updates to `60 Hz` (`requestAnimationFrame`) so audio remains glitch-free.


* **Complete Parameter Inspector (Tabs: `Selected Operator` | `All 6 Operators Matrix`):**
* **Selected Operator View:** Grouped into 4 clean cards:
1. *Oscillator & Pitch:* `Freq Coarse (0..31)`, `Freq Fine (0..99)`, `Detune (-7..+7)`, `Waveform (0..35` dropdown grouped into `Blank`, `Sine`, `Harmonic Sines 2..32`, `Saw 33`, `Square 34`, `Pulse 25% 35`).
2. *Envelope Rates & Levels:* `Rate 1..4` (`0..99`) and `Level 1..4` (`0..99`) with paired slider + numeric input.
3. *Dynamics & LFO Sensitivity:* `Velocity (0..7)`, `AMS (0..3)`, `Rate Scaling (0..7)`.
4. *Keyboard Level Scaling (KLS):* `Breakpoint (0..99` with `C4`/`A0` note readout), `Left Depth (0..99)`, `Right Depth (0..99)`, `Left Curve (-LIN/-EXP/+EXP/+LIN)`, `Right Curve (-LIN/-EXP/+EXP/+LIN)`.


* **All 6 Operators Matrix View:** Compact 6-column table (`OP1`..`OP6`) allowing rapid comparison and inline editing of Ratio, Waveform, Levels, Rates, Velocity, and AMS across all operators simultaneously.


* **Slider Ergonomics (Shared JS Helper `bindParamControl`):**
* Every slider supports: mouse-wheel increment (`±1`, `Shift+wheel` = `±5`), `Shift+drag` fine precision, double-click to reset to default (`INIT PATCH` value), and optimistic local state updates so sliders never snap back during `/api/state` polling.




4. **Bottom Performance Dock:**
* **Pitch Bend Wheel (`-2..+2 st`):** Vertical spring-loaded slider that snaps smoothly back to `0` on release (`POST /api/bend`).
* **Mod Wheel (`0..127`):** Persistent vertical slider (`POST /api/mod-wheel`).
* **Sustain Pedal Button (`Space` or click):** Latching `CC 64` toggle (`POST /api/sustain`).
* **2-Octave Interactive Keyboard (`C3`–`B4`, with `Oct -` / `Oct +` buttons):**
* Pointer click/drag across keys sends `POST /api/note` (`velocity` scaled by vertical click position on the key: top = soft `45`, bottom = hard `127`).
* Global QWERTY keyboard listener (`Z S X D C V G B H N J M` for lower octave, `Q 2 W 3 E R 5 T 6 Y 7 U` for upper octave, ignored when typing in `<input>` fields) with key-repeat guard (`if (e.repeat) return;`).





---

## Step 4 — Verification Checklist

Run the following checks before finishing:

1. `cargo check --workspace` and `cargo test --workspace` — 0 warnings, all unit and integration tests passing.
2. Verify `OP_FIELDS` clamping allows `Waveform = 35` (`pulse 25%`) and `tui::waveform_name_of(33..=35)` returns `"saw"`, `"square"`, `"pulse 25%"`.
3. Start `synth2-server`, open `[http://127.0.0.1:7777](http://127.0.0.1:7777)` in a browser and `synth2-tui` in a terminal, and verify:
* Editing any operator, LFO, or global parameter in either UI updates the other immediately without audio clicks or lock contentions (`contentions == 0` in `GET /api/status`).
