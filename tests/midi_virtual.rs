//! MIDI end-to-end test over an ALSA seq virtual port.
//!
//! Skips gracefully when no ALSA sequencer is available (e.g. containers
//! without /dev/snd/seq).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use midir::MidiOutput;
use synth2::dx7::bank::factory_bank;
use synth2::dx7::patch::Patch;
use synth2::engine::Engine;
use synth2::midi::{MidiStatus, create_virtual_port};

#[test]
fn virtual_port_roundtrip() {
    let engine = Arc::new(Mutex::new(Engine::new(Patch::default())));
    let status = Arc::new(Mutex::new(MidiStatus::default()));
    let bank = Arc::new(factory_bank());
    let preset = Arc::new(Mutex::new(None));
    let port_name = format!("synth2-test-{}", std::process::id());

    let conn = match create_virtual_port(engine.clone(), status.clone(), bank.clone(), preset.clone(), &port_name) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("skipping virtual-port test: {e}");
            return;
        }
    };

    // Find the virtual port among MIDI outputs and send it a note.
    let out = match MidiOutput::new("synth2-test") {
        Ok(o) => o,
        Err(e) => {
            eprintln!("skipping virtual-port test: no MIDI output: {e}");
            return;
        }
    };
    let target = out
        .ports()
        .into_iter()
        .find(|p| out.port_name(p).map(|n| n == port_name).unwrap_or(false));
    let Some(target) = target else {
        eprintln!("skipping: virtual port not visible as an output");
        return;
    };
    let mut tx = match out.connect(&target, "synth2-test-tx") {
        Ok(c) => c,
        Err(e) => {
            eprintln!("skipping virtual-port test: {e}");
            return;
        }
    };

    // Note on: 0x90 <note> <vel>.
    tx.send(&[0x90, 60, 100]).expect("send note-on");
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if engine.lock().unwrap().active_voices() > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for note-on");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(engine.lock().unwrap().any_held());

    // Note off: 0x80 <note> <vel>.
    tx.send(&[0x80, 60, 0]).expect("send note-off");
    let deadline = Instant::now() + Duration::from_secs(3);
    while engine.lock().unwrap().any_held() {
        assert!(Instant::now() < deadline, "timed out waiting for note-off");
        std::thread::sleep(Duration::from_millis(20));
    }

    // Program change: 0xC0 <program>. An in-range program must mirror into
    // the shared preset slot (keeps the GUI/TUI selector in sync).
    let program = 0u8;
    assert!((program as usize) < bank.len(), "test premise: empty bank");
    tx.send(&[0xC0, program]).expect("send program change");
    let deadline = Instant::now() + Duration::from_secs(3);
    while preset.lock().unwrap().is_none() {
        assert!(Instant::now() < deadline, "timed out waiting for program change");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*preset.lock().unwrap(), Some(program as usize));

    drop(tx);
    drop(conn);
}