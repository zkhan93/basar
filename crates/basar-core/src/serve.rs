//! `serve` — the composition root. One session, start to finish
//! (protocol/README.md §1):
//!
//! ```text
//! read camera.json ─▶ connect ─▶ ready ─▶ ┌ ingest thread:  socket → frame bus
//!                                          ├ motion thread:  frame bus → `motion`
//!                                          ├ command thread: stdin  → control
//!                                          └ this thread:    control + health every 2 s
//!   stdin EOF / quit ─▶ close the frame bus, join analysers ─▶ final health ─▶ bye ─▶ exit 0
//!                       broken stream    ─▶ error             ─▶ exit 1
//! ```
//!
//! Everything that decides *what* the core does lives here and only here;
//! the modules it wires together know nothing of each other.

use std::io::BufRead;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bus::event_bus::{self, EventBus, Sink};
use crate::bus::frame_bus::FrameBus;
use crate::camera::Camera;
use crate::health::Stats;
use crate::ingest::{self, End};
use crate::motion;
use crate::protocol::Event;

const HEALTH_EVERY: Duration = Duration::from_secs(2);

pub struct Config {
    pub frame_socket: PathBuf,
    pub camera: PathBuf,
    pub zmq_pub: Option<String>,
}

/// What the other threads tell the session loop.
enum Control {
    Ping,
    Quit,
    Unknown(String),
    Ingest(End),
}

/// Runs one session; returns the process exit code.
pub fn run(config: Config) -> u8 {
    // 1. The camera file, before anything else: a core that cannot say
    //    where things are must not start (§1.2).
    let camera = match std::fs::read_to_string(&config.camera)
        .map_err(|e| e.to_string())
        .and_then(|text| Camera::from_json(&text))
    {
        Ok(c) => c,
        Err(e) => {
            return startup_error("", &format!("camera file {}: {e}", config.camera.display()))
        }
    };

    // 2. The sinks. A ZeroMQ endpoint that cannot be bound is configuration
    //    the user asked for, so it is fatal rather than silently skipped.
    let mut sinks: Vec<Box<dyn Sink>> = vec![Box::new(event_bus::Stdout)];
    if let Some(endpoint) = &config.zmq_pub {
        match event_bus::Zmq::bind(endpoint) {
            Ok(z) => sinks.push(Box::new(z)),
            Err(e) => return startup_error(&camera.id, &e),
        }
    }
    let events = Arc::new(EventBus::new(&camera.id, sinks));

    // 3. Connect: the shell is listening (§1.1).
    let stream = match UnixStream::connect(&config.frame_socket) {
        Ok(s) => s,
        Err(e) => {
            events.publish(Event::Error {
                message: format!("frame socket {}: {e}", config.frame_socket.display()),
            });
            events.close();
            return 2;
        }
    };

    // 4. Ready. The shell sends no frame before this (§1.3).
    events.publish(Event::Ready {
        resolution: [camera.width, camera.height],
        analysers: vec![motion::NAME.into()],
        backend: "none".into(),
    });
    eprintln!(
        "basar-core: camera {} {}x{}, frames from {}",
        camera.id,
        camera.width,
        camera.height,
        config.frame_socket.display()
    );

    let (control, inbox) = mpsc::channel();
    let stats = Arc::new(Stats::default());
    let frames = FrameBus::new();

    {
        let (control, camera, frames, stats) = (
            control.clone(),
            camera.clone(),
            Arc::clone(&frames),
            Arc::clone(&stats),
        );
        std::thread::spawn(move || {
            let end = ingest::run(stream, &camera, &frames, &stats);
            let _ = control.send(Control::Ingest(end));
        });
    }
    // Analysers: each is a frame-bus reader on its own thread, at its own
    // pace (AD-4). Adding one is a cursor and a thread here, nothing else.
    let analysers = vec![{
        let (cursor, camera, events, stats) = (
            frames.cursor(),
            camera.clone(),
            Arc::clone(&events),
            Arc::clone(&stats),
        );
        std::thread::spawn(move || motion::run(cursor, &camera, &events, &stats))
    }];
    std::thread::spawn(move || read_commands(control));

    // 5. The session loop: act on control messages, report health on time.
    let mut next_health = Instant::now() + HEALTH_EVERY;
    let code = loop {
        let wait = next_health.saturating_duration_since(Instant::now());
        match inbox.recv_timeout(wait) {
            Ok(Control::Ping) => events.publish(Event::Pong),
            Ok(Control::Unknown(line)) => events.publish(Event::Error {
                message: format!("unknown command: {line}"),
            }),
            Ok(Control::Quit) | Err(RecvTimeoutError::Disconnected) => break 0,
            // The shell closing the frame socket is not the end of the
            // session — stdin EOF is (§1.4). Keep serving until then.
            Ok(Control::Ingest(End::Closed)) => {
                eprintln!("basar-core: the shell closed the frame socket");
            }
            Ok(Control::Ingest(End::Failed(message))) => {
                events.publish(Event::Error { message });
                break 1;
            }
            Err(RecvTimeoutError::Timeout) => {
                events.publish(Event::Health(stats.report()));
                next_health += HEALTH_EVERY;
            }
        }
    };

    // 6. Stop the analysers before the last report, so its counts are final
    //    and no `motion` can follow `bye`. Closing the bus is the signal.
    frames.close();
    for analyser in analysers {
        let _ = analyser.join();
    }

    // 7. A clean end: the final health, then bye, both delivered before exit.
    if code == 0 {
        events.publish(Event::Health(stats.report()));
        events.publish(Event::Bye);
    }
    events.close();
    code
}

/// The command thread: stdin lines → control messages. EOF is quit (§3).
fn read_commands(control: Sender<Control>) {
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cmd = serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .and_then(|v| v["cmd"].as_str().map(str::to_string));
        let message = match cmd.as_deref() {
            Some("ping") => Control::Ping,
            Some("quit") => Control::Quit,
            // Known to the protocol, but needs a JPEG encoder and the ZeroMQ
            // `frame` topic; not part of conformance in v1.
            Some("snapshot") => {
                Control::Unknown("snapshot (not implemented in this core yet)".into())
            }
            _ => Control::Unknown(line.chars().take(80).collect()),
        };
        let quit = matches!(message, Control::Quit);
        if control.send(message).is_err() || quit {
            return;
        }
    }
    let _ = control.send(Control::Quit);
}

/// A configuration error before any socket exists: one `error` line on
/// stdout, so the shell can show why, and exit code 2.
fn startup_error(camera: &str, message: &str) -> u8 {
    let events = EventBus::new(camera, vec![Box::new(event_bus::Stdout)]);
    events.publish(Event::Error {
        message: message.to_string(),
    });
    events.close();
    eprintln!("basar-core: {message}");
    2
}
