//! synth2-tui — the ratatui control surface for the synth2 server.
//!
//! This binary is a thin client: it owns no audio or MIDI state. All
//! editing, presets, notes and transport commands go to the synth2-server
//! over HTTP at 127.0.0.1; the TUI polls the server's state endpoint and
//! renders the snapshot locally.
//!
//! Usage:
//!   synth2-tui [--host HOST] [--port PORT]   (defaults 127.0.0.1:7777)

use std::time::{Duration, Instant};

use crossterm::event::{self, Event, EnableMouseCapture};
use crossterm::execute;

use synth2::client::Client;
use synth2::tui::{ui, App};

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 7777;
const POLL_INTERVAL: Duration = Duration::from_millis(33);
const REFRESH_INTERVAL: Duration = Duration::from_millis(100);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let host = arg_value(&args, "--host").unwrap_or_else(|| DEFAULT_HOST.into());
    let port = arg_value(&args, "--port")
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT);

    let client = Client::new(&host, port);
    let mut app = App::new(client);
    app.refresh();
    app.load_bank();

    ratatui::run(|terminal| {
        let _ = execute!(std::io::stdout(), EnableMouseCapture);
        let mut last_draw = Instant::now();
        let mut last_refresh = Instant::now() - REFRESH_INTERVAL; // force immediate refresh
        while !app.quit {
            let has_event = event::poll(POLL_INTERVAL).unwrap_or(false);
            if has_event {
                drain_events(&mut app);
            }
            if last_refresh.elapsed() >= REFRESH_INTERVAL {
                app.refresh();
                last_refresh = Instant::now();
            }
            if last_draw.elapsed() >= POLL_INTERVAL {
                if terminal.draw(|f| ui(&mut app, f)).is_err() {
                    break;
                }
                last_draw = Instant::now();
            }
        }
        let _ = execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
    });
}

/// Drain every queued key/mouse event without blocking.
fn drain_events(app: &mut App) {
    loop {
        if !event::poll(Duration::from_millis(0)).unwrap_or(false) {
            break;
        }
        if let Ok(ev) = event::read() {
            match ev {
                Event::Key(kv) => app.handle_key(kv.code, kv.modifiers),
                Event::Mouse(me) => app.handle_mouse(me),
                _ => {}
            }
        }
    }
}

/// `arg_value --flag value`
fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}
