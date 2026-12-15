# synth2

synth2 is a Yamaha DX7-style FM synthesizer written in Rust. It is split into
a backend server and two frontends: a terminal UI and a browser GUI. The
server owns the synthesis engine, MIDI input and the audio stream, and serves
an HTTP API plus the browser interface on `127.0.0.1`; both frontends are thin
HTTP clients that drive the synth live — TUI and GUI edits apply immediately
to ringing notes.

## Features

- DX7-style FM synthesis: 32 algorithms, 6 operators, envelope + LFO, 128-instrument factory bank (`instruments/`)
- Live editing of operators, LFO, algorithm, feedback and volume via keyboard, mouse or browser
- Browser GUI (embedded HTML/CSS/JS) with a piano keyboard, knobs and transport controls
- Terminal UI (ratatui) with full keyboard/mouse control
- MIDI input over midir (hardware ports plus an optional virtual `synth2` port on Unix), including note on/off, pitch bend, all-notes-off and program change → preset
- Audio output via cpal / ALSA (PipeWire through pipewire-alsa), 44.1 kHz stereo with a 512-frame buffer (~11.6 ms output latency, tunable with `--buffer N`; 256 frames ≈ 5.8 ms verified glitch-free); the render callback runs at real-time priority (cpal `realtime` feature) so playback stays glitch-free under desktop load
- Offline render modes: full chord-progression WAV render, single-note WAV render, preset export to JSON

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
- Optional: a MIDI input device (a virtual port is created automatically on Unix if none is found)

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
the GUI URL; open http://127.0.0.1:7777/ in a browser. `--host` and `--port`
(defaults `127.0.0.1:7777`) can be changed, the starting patch can come
from `--patch FILE.json` instead of `--preset N` (index 0..=127), and
`--buffer N` sets the output buffer in frames (default 512 ≈ 11.6 ms
latency; lower is more responsive but needs more render headroom — the
server falls back to larger periods automatically if the device rejects one).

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
```

`--render` defaults to 4.0 s; `--render-note` defaults to note 60, velocity 100,
2.5 s total and 1.0 s note-off, with output file `note<NOTE>.wav`;
`--export-presets` defaults to `presets.json`.

## Controls

### TUI client

- Keys:
  - `q` — quit
  - `1`–`6` — select operator 1–6 (resets `lfo_mode`)
  - `Tab` / `Shift+Tab` / `BackTab` — cycle the selected field (backwards on Shift/BackTab)
  - `←`/`→` — adjust ±1; `↑`/`↓` — adjust ±5
  - `[`/`]` — previous / next algorithm (0..=31)
  - `f`/`F` — feedback −1 / +1 (0..=7)
  - `l` — toggle LFO edit mode (arrows then adjust LFO fields)
  - `+`/`=` and `-` — volume +5 / −5 (0..=99)
  - `,` / `.` — previous / next built-in preset
  - `s` — save prompt; `o` — load prompt (type name, Enter to confirm, Esc to cancel)
  - `r` — audition C4 (250 ms)
  - `Esc` — exit LFO edit mode / ready
- Mouse:
  - Left-click on an operator row / field row (in the edit or LFO panels) selects it
  - Drag left/right adjusts the selected value (Shift = ×5 step)
  - Scroll wheel up/down adjusts the selected value (Shift = ×5 step)

### Web GUI

- Piano keyboard: computer-keyboard mapping over 2 octaves (C4–B5, 60..83). Keys:
  `a=C4, w=C#4, s=D4, e=D#4, d=E4, f=F4, t=F#4, g=G4, y=G#4, h=A4, u=A#4, j=B4, k=C5`;
  **Shift** plays the same key one octave up. The on-screen white/black keys are
  clickable/draggable too.
- Drag/wheel on the knob adjusts the selected field; arrow keys (←→ ±1, ↑↓ ±5)
  and `Tab` cycle the selected field.
- Buttons: prev/next operator, prev/next field, prev/next algorithm, volume −/+,
  LFO toggle, preset prev/next, audition (Enter), all notes off.
- `l` — toggle LFO edit mode; `Enter` — audition.
- Save/load modal opened via the Save / Load buttons; typing a name + Enter saves
  `patches/<name>.json` or loads it.

## HTTP API

| Method | Path              | Purpose                                   |
|--------|-------------------|-------------------------------------------|
| GET    | `/`               | Serve the browser GUI                       |
| GET    | `/style.css`      | Serve GUI stylesheet                        |
| GET    | `/app.js`         | Serve GUI JavaScript                        |
| GET    | `/api/state`      | Full state snapshot (patch, voices, events, presets…) |
| GET    | `/api/status`     | Compact status payload                      |
| POST   | `/api/patch`      | Apply a partial patch (name/algorithm/feedback/volume/LFO…) |
| POST   | `/api/operator`    | Set one operator field (op 0..=5, field 0..=13) |
| POST   | `/api/lfo`         | Set one LFO field (field 0..=4)             |
| POST   | `/api/preset`     | Load built-in preset by index               |
| POST   | `/api/note`       | Note on/off (`on` defaults to true)         |
| POST   | `/api/audition`   | Play a 250 ms C4 audition note              |
| POST   | `/api/all-notes-off` | All notes off                           |
| POST   | `/api/save`       | Persist current patch to `patches/<name>.json` |
| POST   | `/api/load`       | Load a patch from `patches/<name>.json`     |
| GET    | `/api/presets`    | List built-in presets (index + name)        |

## Screenshots

![Browser GUI](docs/screenshots/web-gui.png)

*Browser GUI*

![TUI client](docs/screenshots/tui.png)

*TUI client*

## Project layout

```
src/
  lib.rs          # library root
  dx7/            # FM engine: algorithm.rs, operator.rs, patch.rs
  audio.rs        # cpal/ALSA audio output
  midi.rs         # midir MIDI input + parser
  engine.rs       # synthesis engine (voices, envelopes, output mix)
  server.rs       # HTTP routes + GUI assets (embedded)
  client.rs       # HTTP client used by the TUI
  edit.rs         # field/LFO editing helpers
  wav.rs          # WAV I/O (offline render)
  tui.rs          # ratatui UI
  bin/
    synth2-server.rs   # backend binary
    synth2-tui.rs      # TUI binary
web/
  index.html      # browser GUI markup (embedded)
  style.css       # GUI styles (embedded)
  app.js          # GUI logic (embedded)
```

## Development

```sh
cargo test
```

runs unit and integration tests ( engine, dx7, MIDI parser, server handlers,
offline render, TUI logic). Audio and MIDI are verified live against the real
system rather than in CI — run the server with your own audio device and MIDI
input to confirm them.
