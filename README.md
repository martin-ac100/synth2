# synth2

synth2 is a Yamaha DX7-style FM synthesizer written in Rust. It is split into
a backend server and two frontends: a terminal UI and a browser GUI. The
server owns the synthesis engine, MIDI input and the audio stream, and serves
an HTTP API plus the browser interface on `127.0.0.1`; both frontends are thin
HTTP clients that drive the synth live — TUI and GUI edits apply immediately
to ringing notes.

## Features

- DX7-style FM synthesis: 32 algorithms, 6 operators, amplitude envelope +
  pitch envelope (PEG), LFO, feedback
- 128-instrument factory bank (`instruments/`, five groups: piano, e.piano,
  organ, strings, synth) with keyboard level/rate scaling (KLS/KRS); tonal
  voices keep every active carrier on an integer ratio — unison width comes
  from `detune`, and a QA test enforces it (`tonal_carriers_use_harmonic_ratios`)
- Studio browser GUI (embedded HTML/CSS/JS): SVG algorithm diagram, operator
  strip with mute/solo/copy/paste, draggable ADSR envelope editor, 22-field
  operator inspector (incl. output level and fixed-frequency operators),
  searchable 128-patch bank, master FX rack (reverb/chorus) with an osc
  key-sync toggle, bend/mod wheels, sustain and a C3–B4 keyboard with
  velocity by strike height
- Terminal UI (ratatui): operator list with level sparklines, envelope graph,
  algorithm matrix, Voice/FX panel, bank browser and full keyboard/mouse control
- MIDI input over midir (hardware ports plus an optional virtual `synth2`
  port on Unix), including note on/off, pitch bend, all-notes-off and program
  change → preset
- Audio output via cpal / ALSA (PipeWire through pipewire-alsa), 44.1 kHz
  stereo with a 512-frame buffer (~11.6 ms output latency, tunable with
  `--buffer N`; 256 frames ≈ 5.8 ms verified glitch-free); the render callback
  runs at real-time priority (cpal `realtime` feature) so playback stays
  glitch-free under desktop load
- Offline render modes: full chord-progression WAV render, single-note WAV
  render, preset export to JSON, bank export to one JSON file per instrument

## Architecture

```
┌──────────────┐                                          ┌──────────────────┐
│  synth2-tui  │ ◄------------------------------------►   │  synth2-server   │
└──────────────┘                                          │                  │
                           HTTP · 127.0.0.1:7777           │  ┌──────────────┐│
┌──────────────┐                                          │  │ DX7 engine   ││
│ browser GUI  │ ◄------------------------------------►   │  ├──────────────┤│
│ (web/)       │                                          │  │ MIDI input   ││
└──────────────┘                                          │  ├──────────────┤│
                                                           │  │ audio out    ││
                                                           │  └──────────────┘│
                                                           └──────────────────┘
```

The server owns all state and effects: the FM engine, MIDI connections and
the audio stream. It serves the embedded GUI (HTML/CSS/JS are compiled into
the binary) and a JSON API over `127.0.0.1`. The TUI and the browser GUI do
not hold audio or MIDI state; they poll the state endpoint and send edit
requests to the server over HTTP. This keeps one source of truth for the
patch and guarantees both clients stay in sync.

## Requirements

- Rust toolchain (edition 2024)
- Linux with ALSA / PipeWire audio output (via pipewire-alsa)
- Optional: a MIDI input device (a virtual port is created automatically on
  Unix if none is found)

## Build

```sh
cargo build
```

## Usage

### Server (live mode)

```sh
cargo run --bin synth2-server -- --preset 0
```

starts the backend (engine + MIDI + audio + HTTP API + GUI). The server prints
the GUI URL; open http://127.0.0.1:7777/ in a browser. Flags:

- `--host` / `--port` — bind address (defaults `127.0.0.1:7777`)
- `--preset N` — starting bank index (0..=127), or `--patch FILE.json`
- `--bank DIR` — instrument bank directory (default `instruments/`; falls back
  to the embedded factory bank when the directory is missing or empty)
- `--buffer N` — output buffer in frames (default 512 ≈ 11.6 ms latency; lower
  is more responsive but needs more render headroom — the server falls back to
  larger periods automatically if the device rejects one)

### TUI

With the server running:

```sh
cargo run --bin synth2-tui
```

(`--host` / `--port` optional, defaults 127.0.0.1:7777.) The TUI connects over
HTTP and renders the snapshot locally.

### Offline modes

No audio device or MIDI needed. Exact flags from `src/bin/synth2-server.rs`:

```sh
# Render a scripted chord progression (C — Am — F — G, one per second) to WAV
synth2-server --render OUT.wav [--seconds N] [--preset N|--patch FILE]

# Render a single note to WAV
synth2-server --render-note NOTE [--velocity V] [--seconds N] [--note-off T] [--outfile FILE]

# Export the built-in presets to JSON
synth2-server --export-presets [OUT.json]

# Export the 128-instrument factory bank, one JSON file per instrument
synth2-server --export-bank [DIR]        # default DIR: instruments
```

`--render` defaults to 4.0 s; `--render-note` defaults to note 60, velocity
100, 2.5 s total and 1.0 s note-off, with output file `note<NOTE>.wav`;
`--export-presets` defaults to `presets.json`.

## Controls

### TUI client

- Keys:
  - `q` — quit; `!` — panic (all notes off)
  - `1`–`6` — select operator 1–6 (resets `lfo_mode`)
  - `Tab` / `Shift+Tab` / `BackTab` — cycle the selected field (backwards on
    Shift/BackTab)
  - `←`/`→` — adjust ±1; `↑`/`↓` — adjust ±5
  - `e` / `t` — jump to the envelope fields (Rate 1 ⇄ Level 1) / Freq Coarse
  - `[`/`]` — previous / next algorithm (0..=31)
  - `f`/`F` — feedback −1 / +1 (0..=7)
  - `l` — toggle Voice/FX edit mode (arrows then adjust LFO fields,
    then reverb mix/decay/damp, chorus mix and osc key sync)
  - `+`/`=` and `-` — volume +5 / −5 (0..=99)
  - `,` / `.` — previous / next bank instrument; `g` / `G` — previous / next
    group
  - `Shift+B` — bank browser prompt (type to filter, Enter to load)
  - `z x c v b n m` — audition row: play C4, D4, E4, F4, G4, A4, B4
  - `Space` — toggle sustain; `r` — audition C4 (250 ms)
  - `Shift+C` / `Shift+V` — copy / paste the selected operator's patch
  - `Shift+M` — mute / unmute the selected operator
  - `Shift+N` — rename prompt; `s` — save prompt; `o` — load prompt
    (type name, Enter to confirm, Esc to cancel)
  - `Esc` — exit Voice/FX edit mode / ready
- Mouse:
  - Left-click on an operator row / field row (in the edit or Voice/FX panels)
    selects it
  - Drag left/right adjusts the selected value (Shift = ×5 step)
  - Scroll wheel up/down adjusts the selected value (Shift = ×5 step)

### Web GUI

- Piano keyboard (C3–B4 window): playback row `A W S E D F T G Y H U J K`
  plays C3 up to C4 including the black keys; `Z` / `X` shift the octave
  window. Keys are matched by physical key (`e.code`), so the row works on
  any keyboard layout. On-screen keys are clickable/draggable and click
  velocity follows the strike height on the key.
- `1`–`6` — select operator; `Space` — sustain; `Enter` — audition;
  `[` / `]` — previous / next instrument (`Shift` — group); `/` — focus the
  bank search; `Esc` — layered: clears the search, closes popovers, or
  panics (all notes off + stuck highlights cleared).
- Operator strip: click a card to select it; `M` / `S` / copy / paste buttons
  per operator (levels are stashed and restored on unmute); fixed-frequency
  operators show their frequency in Hz instead of a ratio.
- Envelope panel: drag the four ADSR points — horizontal = rate, vertical =
  level; readout under the graph.
- Inspector: 22 operator fields in four sections (oscillator, pitch & output,
  envelope rates & levels, dynamics & LFO sensitivity, keyboard level
  scaling with a C4 readout), plus an "All 6 operators" matrix view.
- Bottom dock: bend (spring-loaded) and mod wheels, sustain button, octave
  shift; group chips, a text search box and a preset dropdown filter the
  128-instrument bank.
- Left column: algorithm stepper with feedback and an oscillator key-sync
  toggle, the LFO section and a master FX rack (reverb mix/decay/damp,
  chorus mix, 0..99).
- Drag or wheel on a slider adjusts it (±1, Shift ±5); double-click resets it
  to the factory value. Edits apply optimistically and never snap back while
  the 250 ms state poll runs.

## HTTP API

| Method | Path              | Purpose                                   |
|--------|-------------------|-------------------------------------------|
| GET    | `/`               | Serve the browser GUI                       |
| GET    | `/style.css`      | Serve GUI stylesheet                        |
| GET    | `/app.js`         | Serve GUI JavaScript                        |
| GET    | `/api/state`      | Full state snapshot (patch, voices, events, presets…) |
| GET    | `/api/status`     | Compact status payload                      |
| POST   | `/api/patch`      | Apply a partial patch (name/algorithm/feedback/volume/LFO/reverb/chorus/PEG…) |
| POST   | `/api/operator`   | Set one operator field (op 0..=5, field 0..=21 or name) |
| POST   | `/api/lfo`        | Set one LFO field (field 0..=4)             |
| POST   | `/api/preset`     | Load built-in bank instrument by index      |
| POST   | `/api/note`       | Note on/off (`on` defaults to true)         |
| POST   | `/api/audition`   | Play a 250 ms C4 audition note              |
| POST   | `/api/all-notes-off` | All notes off                           |
| POST   | `/api/sustain`    | Sustain pedal (CC 64) down/up               |
| POST   | `/api/mod-wheel`  | Mod wheel position (0..=1)                  |
| POST   | `/api/bend`       | Pitch bend (semitones, −2..=+2)             |
| POST   | `/api/save`       | Persist current patch to `patches/<name>.json` |
| POST   | `/api/load`       | Load a patch from `patches/<name>.json`     |
| GET    | `/api/presets`    | List built-in bank instruments (index + name) |
| GET    | `/api/bank`       | Full bank listing (grouped)                 |
| GET    | `/api/patches`    | List saved user patches in `patches/`       |

## Screenshots

![Browser GUI](docs/screenshots/web-gui.png)

*Studio browser GUI — algorithm diagram, operator strip, draggable ADSR,
master FX rack and the C3–B4 keyboard (CHORUS E.PIANO)*

![TUI client](docs/screenshots/tui.png)

*TUI client — operator list, 22-field editor, algorithm matrix, envelope
graph and Voice/FX panel (CHORUS E.PIANO)*

## Project layout

```
src/
  lib.rs          # library root
  dx7/            # FM engine: algorithm.rs, operator.rs, patch.rs, bank.rs
  audio.rs        # cpal/ALSA audio output
  midi.rs         # midir MIDI input + parser
  engine.rs       # synthesis engine (voices, envelopes, output mix)
  server.rs       # HTTP routes + GUI assets (embedded)
  client.rs       # HTTP client used by the TUI
  edit.rs         # field/LFO/FX editing helpers (OP_FIELDS, FX_FIELDS, ranges)
  wav.rs          # WAV I/O (offline render)
  tui.rs          # ratatui UI
  bin/
    synth2-server.rs   # backend binary
    synth2-tui.rs      # TUI binary
web/
  index.html      # browser GUI markup (embedded)
  style.css       # GUI styles (embedded)
  app.js          # GUI logic (embedded)
instruments/      # exported factory bank (one JSON file per instrument)
patches/          # user-saved patches
```

## Development

```sh
cargo test --workspace
```

runs the 153 unit and integration tests (engine, dx7 bank QA suite, MIDI
parser, server handlers, offline render, TUI logic, virtual MIDI port). The
bank QA suite guards the sound design: decay polarity and two-stage sustain,
audible top register under KLS, active feedback operators and the harmonic-
ratio rule for tonal carriers. Audio and MIDI are verified live against the
real system rather than in CI — run the server with your own audio device and
MIDI input to confirm them.