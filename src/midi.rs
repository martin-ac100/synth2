//! MIDI input: byte-stream parsing and ALSA/PipeWire port connections.
//!
//! The parser handles running status, sysex boundaries and real-time messages
//! so a raw byte stream from any MIDI source becomes a clean event stream.
//! Connections are managed with `midir`; every hardware input port (and an
//! optional virtual port) feeds the same engine.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use midir::MidiInput;
pub use midir::MidiInputConnection;
#[cfg(unix)]
use midir::ext::VirtualInput;

use crate::dx7::patch::{Patch, PRESETS};
use crate::engine::Engine;

/// Pitch bend range in semitones for full 14-bit deflection (GM standard).
pub const BEND_RANGE_SEMITONES: f32 = 2.0;

/// A decoded MIDI musical event.
#[derive(Clone, Debug, PartialEq)]
pub enum MidiEvent {
    /// Note-on with velocity 1..=127.
    NoteOn { note: u8, velocity: u8 },
    /// Note-off (including note-on with velocity 0).
    NoteOff { note: u8 },
    /// Pitch bend; `semitones` is signed, range ±BEND_RANGE_SEMITONES.
    Bend { semitones: f32 },
    /// Mod wheel (CC 1), normalized to 0.0..=1.0.
    ModWheel(f32),
    /// All notes off (CC 123), OMN on (CC 124) or controller reset (CC 121).
    AllNotesOff,
    /// Sustain pedal (CC 64): `true` = pedal down.
    Sustain(bool),
    /// Program change 0..=127 (loads a preset when in range).
    ProgramChange { program: u8 },
}

/// Apply a decoded event to the engine (omni: all channels accepted).
///
/// Program changes load from the embedded factory presets ([`PRESETS`]);
/// the live server routes program changes through its loaded instrument
/// bank instead (see [`MidiHandler`]).
pub fn apply_event(engine: &mut Engine, ev: MidiEvent) {
    match ev {
        MidiEvent::NoteOn { note, velocity } => engine.note_on(note, velocity),
        MidiEvent::NoteOff { note } => engine.note_off(note),
        MidiEvent::Bend { semitones } => engine.set_bend(semitones),
        MidiEvent::ModWheel(value) => engine.set_mod_wheel(value),
        MidiEvent::AllNotesOff => engine.all_notes_off(),
        MidiEvent::Sustain(down) => engine.set_sustain(down),
        MidiEvent::ProgramChange { program } => {
            if let Some(preset) = PRESETS.get(program as usize) {
                engine.set_patch(preset.clone());
            }
        }
    }
}

/// Incremental MIDI byte-stream parser with running-status support.
///
/// Feed raw bytes with [`Parser::push`]; complete events are appended to the
/// output vector. Sysex blocks are skipped, real-time messages are consumed
/// without disturbing the running status.
#[derive(Clone, Debug, Default)]
pub struct Parser {
    /// Current channel status byte (high nibble = message type).
    status: Option<u8>,
    /// Data bytes collected for the message in progress.
    data: Vec<u8>,
    /// Data bytes still expected (0 = waiting for a status byte).
    expect: usize,
    /// True inside a sysex block.
    in_sysex: bool,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of data bytes for a channel status, or 0 if not a 2/3-byte
    /// message. `None` means "not a channel message we track".
    fn data_len(status: u8) -> Option<usize> {
        match status & 0xF0 {
            0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => Some(2),
            0xC0 | 0xD0 => Some(1),
            _ => None,
        }
    }

    /// Feed one raw MIDI byte; decoded events are pushed to `out`.
    pub fn push(&mut self, byte: u8, out: &mut Vec<MidiEvent>) {
        if self.in_sysex {
            if byte == 0xF7 {
                self.in_sysex = false;
                self.status = None;
            }
            return;
        }

        if byte & 0x80 != 0 {
            let status = byte;
            match status {
                0xF0..=0xF7 => {
                    // Sysex start/end (and escapes): ignore the block.
                    self.in_sysex = status == 0xF0;
                    self.status = None;
                    self.data.clear();
                    self.expect = 0;
                    return;
                }
                0xF8..=0xFF => {
                    // Real-time: consumed without affecting running status.
                    return;
                }
                _ => {
                    // Channel status byte: start a new message. The status
                    // byte itself is never a data byte.
                    self.status = Some(status);
                    self.data.clear();
                    self.expect = Self::data_len(status).unwrap_or(0);
                    return;
                }
            }
        }

        // Data byte path.
        let Some(status) = self.status else {
            return; // stray data byte: ignore
        };
        if self.expect == 0 {
            return;
        }
        self.data.push(byte);
        self.expect -= 1;
        if self.expect == 0 {
            if let Some(ev) = decode(status, &self.data) {
                out.push(ev);
            }
            match Self::data_len(status) {
                Some(2) => {
                    // Running status: re-arm for another message of the
                    // same type (the status byte is kept).
                    self.data.clear();
                    self.expect = 2;
                }
                _ => {
                    // 1-byte messages (program change, aftertouch) do not
                    // support running status.
                    self.status = None;
                }
            }
        }
    }
}

/// Decode a complete message (status + data bytes) into an event.
fn decode(status: u8, data: &[u8]) -> Option<MidiEvent> {
    match status & 0xF0 {
        0x80 => Some(MidiEvent::NoteOff { note: data[0] }),
        0x90 => {
            let velocity = data[1];
            if velocity == 0 {
                Some(MidiEvent::NoteOff { note: data[0] })
            } else {
                Some(MidiEvent::NoteOn { note: data[0], velocity })
            }
        }
        0xB0 => {
            let controller = data[0];
            match controller {
                1 => Some(MidiEvent::ModWheel(data[1] as f32 / 127.0)),
                64 => Some(MidiEvent::Sustain(data[1] >= 64)),
                121 | 123 | 124 => Some(MidiEvent::AllNotesOff),
                _ => None,
            }
        }
        0xC0 => Some(MidiEvent::ProgramChange { program: data[0] }),
        0xE0 => {
            // 14-bit value: LSB first, then MSB.
            let value = ((data[1] as u16) << 7) | data[0] as u16;
            let semitones = (value as f32 - 8192.0) / 8192.0 * BEND_RANGE_SEMITONES;
            Some(MidiEvent::Bend { semitones })
        }
        _ => None,
    }
}

/// Live MIDI status surfaced to the TUI.
#[derive(Clone, Debug, Default)]
pub struct MidiStatus {
    /// Names of the connected input ports.
    pub ports: Vec<String>,
    /// Total decoded events since startup.
    pub events: u64,
    /// Most recent event, as a short label.
    pub last: String,
    /// Unix time (seconds) of the last event, for the TUI's activity lamp.
    pub last_at: u64,
}

/// Shared state handed to every midir callback.
pub struct MidiHandler {
    parser: Parser,
    engine: Arc<Mutex<Engine>>,
    status: Arc<Mutex<MidiStatus>>,
    /// The active instrument bank (loaded from disk at startup, or the
    /// embedded factory bank). ProgramChange 0..=127 indexes into it.
    bank: Arc<Vec<Patch>>,
    /// Preset slot shared with the server: a ProgramChange that loads a
    /// bank instrument records its index here, so the GUI/TUI preset
    /// selector stays in sync with hardware controllers.
    preset: Arc<Mutex<Option<usize>>>,
}

impl MidiHandler {
    fn handle(&mut self, bytes: &[u8]) {
        let mut evs = Vec::new();
        for &b in bytes {
            self.parser.push(b, &mut evs);
        }
        for ev in evs {
            match &ev {
                MidiEvent::ProgramChange { program } => {
                    // Load from the active bank and mirror the index into
                    // the shared preset slot (out-of-range programs change
                    // nothing, so the slot keeps its previous value).
                    let p = *program as usize;
                    if p < self.bank.len() {
                        if let Ok(engine) = self.engine.lock() {
                            engine.set_patch(self.bank[p].clone());
                        }
                        if let Ok(mut slot) = self.preset.lock() {
                            *slot = Some(p);
                        }
                    }
                }
                _ => {
                    if let Ok(mut engine) = self.engine.lock() {
                        apply_event(&mut engine, ev.clone());
                    }
                }
            }
            if let Ok(mut st) = self.status.lock() {
                st.events += 1;
                st.last = match &ev {
                    MidiEvent::NoteOn { note, velocity } => {
                        format!("note on {} vel {}", note_name(*note), velocity)
                    }
                    MidiEvent::NoteOff { note } => format!("note off {}", note_name(*note)),
                    MidiEvent::Bend { semitones } => format!("bend {semitones:+.1} st"),
                    MidiEvent::ModWheel(value) => format!("mod wheel {value:.2}"),
                    MidiEvent::AllNotesOff => "all notes off".into(),
                    MidiEvent::Sustain(down) => {
                        format!("sustain {}", if *down { "on" } else { "off" })
                    }
                    MidiEvent::ProgramChange { program } => format!("program {}", program + 1),
                };
                st.last_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
            }
        }
    }
}

/// MIDI note name, e.g. 60 -> "C4".
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let n = note.min(127) as usize;
    format!("{}{}", NAMES[n % 12], (n as i64 / 12) - 1)
}

/// Connect to every hardware MIDI input port. Returns one connection per
/// port (kept alive by the caller). Ports that fail to connect are skipped
/// and reported in `failed`. `bank` is the active instrument bank Program
/// changes index into; `preset` is the shared preset slot the handlers
/// record ProgramChange loads into.
pub fn connect_hardware(
    engine: Arc<Mutex<Engine>>,
    status: Arc<Mutex<MidiStatus>>,
    bank: Arc<Vec<Patch>>,
    preset: Arc<Mutex<Option<usize>>>,
) -> (Vec<MidiInputConnection<MidiHandler>>, Vec<String>) {
    let mut connections = Vec::new();
    let mut failed = Vec::new();
    let probe = MidiInput::new("synth2-probe");
    let Ok(probe) = probe else {
        return (connections, vec!["MIDI backend unavailable".into()]);
    };
    for port in probe.ports() {
        let name = probe.port_name(&port).unwrap_or_else(|_| "unknown".into());
        match MidiInput::new("synth2") {
            Ok(input) => match input.connect(&port, "synth2", |
                _ts, bytes, handler: &mut MidiHandler| {
                handler.handle(bytes);
            }, MidiHandler {
                parser: Parser::new(),
                engine: engine.clone(),
                status: status.clone(),
                bank: bank.clone(),
                preset: preset.clone(),
            }) {
                Ok(conn) => {
                    if let Ok(mut st) = status.lock() {
                        st.ports.push(name.clone());
                    }
                    connections.push(conn);
                }
                Err(e) => failed.push(format!("{name}: {e}")),
            },
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    (connections, failed)
}

/// Create a virtual MIDI input port (ALSA seq / PipeWire): other applications
/// can play the synth without any hardware controller. Returns the connection
/// (keep it alive) and the port name.
#[cfg(unix)]
pub fn create_virtual_port(
    engine: Arc<Mutex<Engine>>,
    status: Arc<Mutex<MidiStatus>>,
    bank: Arc<Vec<Patch>>,
    preset: Arc<Mutex<Option<usize>>>,
    port_name: &str,
) -> Result<MidiInputConnection<MidiHandler>, String> {
    let input = MidiInput::new("synth2-virtual").map_err(|e| e.to_string())?;
    let conn = input
        .create_virtual(
            port_name,
            |_ts, bytes, handler: &mut MidiHandler| {
                handler.handle(bytes);
            },
            MidiHandler {
                parser: Parser::new(),
                engine: engine.clone(),
                status: status.clone(),
                bank: bank.clone(),
                preset: preset.clone(),
            },
        )
        .map_err(|e| e.to_string())?;
    if let Ok(mut st) = status.lock() {
        st.ports.push(format!("{port_name} (virtual)"));
    }
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_on_off_pair() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0x90, &mut out);
        p.push(60, &mut out);
        p.push(100, &mut out);
        p.push(0x80, &mut out);
        p.push(60, &mut out);
        p.push(64, &mut out);
        assert_eq!(
            out,
            vec![
                MidiEvent::NoteOn { note: 60, velocity: 100 },
                MidiEvent::NoteOff { note: 60 },
            ]
        );
    }

    #[test]
    fn note_on_velocity_zero_is_note_off() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0x90, &mut out);
        p.push(60, &mut out);
        p.push(0, &mut out);
        assert_eq!(out, vec![MidiEvent::NoteOff { note: 60 }]);
    }

    #[test]
    fn running_status() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        // First note with status, second without.
        p.push(0x90, &mut out);
        p.push(60, &mut out);
        p.push(100, &mut out);
        p.push(62, &mut out); // running status: note number
        p.push(100, &mut out); // velocity
        assert_eq!(out.len(), 2);
        assert_eq!(out[1], MidiEvent::NoteOn { note: 62, velocity: 100 });
    }

    #[test]
    fn pitch_bend_14bit() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0xE0, &mut out);
        p.push(0x00, &mut out); // LSB
        p.push(0x40, &mut out); // MSB -> value 8192 (center)
        assert_eq!(out.len(), 1);
        assert!(out[0] == MidiEvent::Bend { semitones: 0.0 });

        out.clear();
        p.push(0xE0, &mut out);
        p.push(0x7F, &mut out); // LSB 127
        p.push(0x7F, &mut out); // MSB 127 -> value 16383 (max)
        match out[0] {
            MidiEvent::Bend { semitones } => {
                assert!(semitones > BEND_RANGE_SEMITONES - 0.1);
            }
            _ => panic!("expected bend"),
        }
    }

    #[test]
    fn all_notes_off_controller() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0xB0, &mut out);
        p.push(123, &mut out);
        p.push(0, &mut out);
        assert_eq!(out, vec![MidiEvent::AllNotesOff]);
    }

    #[test]
    fn sysex_is_skipped() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0xF0, &mut out);
        p.push(0x43, &mut out);
        p.push(0x12, &mut out);
        p.push(0xF7, &mut out);
        p.push(0x90, &mut out);
        p.push(60, &mut out);
        p.push(100, &mut out);
        assert_eq!(out, vec![MidiEvent::NoteOn { note: 60, velocity: 100 }]);
    }

    #[test]
    fn real_time_does_not_break_running_status() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0x90, &mut out);
        p.push(0xF8, &mut out); // timing clock inside a message: ignored
        p.push(60, &mut out);
        p.push(100, &mut out);
        assert_eq!(out, vec![MidiEvent::NoteOn { note: 60, velocity: 100 }]);
    }

    #[test]
    fn program_change() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0xC0, &mut out);
        p.push(2, &mut out);
        assert_eq!(out, vec![MidiEvent::ProgramChange { program: 2 }]);
    }

    #[test]
    fn mod_wheel_cc1_decode() {
        let mut p = Parser::new();
        let mut out = Vec::new();
        p.push(0xB0, &mut out);
        p.push(1, &mut out);
        p.push(127, &mut out);
        assert_eq!(out, vec![MidiEvent::ModWheel(1.0)]);
        // Mid position normalizes against 127.
        let mut p2 = Parser::new();
        let mut out2 = Vec::new();
        p2.push(0xB0, &mut out2);
        p2.push(1, &mut out2);
        p2.push(64, &mut out2);
        assert_eq!(out2, vec![MidiEvent::ModWheel(64.0 / 127.0)]);
        // CC 64 still decodes as sustain alongside it.
        let mut p3 = Parser::new();
        let mut out3 = Vec::new();
        p3.push(0xB0, &mut out3);
        p3.push(64, &mut out3);
        p3.push(100, &mut out3);
        assert_eq!(out3, vec![MidiEvent::Sustain(true)]);
    }

    #[test]
    fn note_names() {
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(69), "A4");
        assert_eq!(note_name(21), "A0");
    }
}