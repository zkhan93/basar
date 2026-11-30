//! basar-core — frames in, facts out.
//!
//! The vision core of the robot (docs/ARCHITECTURE.md). A shell owns the
//! camera and streams frames over an AF_UNIX socket; this binary turns them
//! into events on stdout and, optionally, ZeroMQ. The contract is
//! protocol/README.md; where this code and that file disagree, this code is
//! wrong.
//!
//! Where things are — each module is one idea from the architecture:
//!
//! | module | idea |
//! | --- | --- |
//! | [`camera`] | the camera, as data: `camera.json`, and pixel → bearing (AD-6, AD-9) |
//! | [`frame`] | the wire's frame: header, validation, reading one off a socket (AD-3) |
//! | [`bus::frame_bus`] | the newest frame wins: one slot, a cursor per reader (AD-4) |
//! | [`bus::event_bus`] | fan-out of events to stdout and ZeroMQ, one thread per sink |
//! | [`protocol`] | the events and their envelope, as JSON (AD-8) |
//! | [`health`] | the counters behind the `health` event |
//! | [`motion`] | the motion analyser: frame differencing → `motion` with a bearing |
//! | [`ingest`] | the thread that reads the socket and feeds the frame bus |
//! | [`serve`] | the composition root: wires the above together and runs a session |
//!
//! No device code (AD-1) and no async runtime, as in Raneen's core.

mod bus;
mod camera;
mod frame;
mod health;
mod ingest;
mod motion;
mod protocol;
mod serve;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
basar-core — frames in, facts out (protocol/README.md)

USAGE:
    basar-core serve --frame-socket <path> --camera <camera.json> [--zmq-pub <endpoint>]

    --frame-socket   AF_UNIX socket the shell listens on; the core connects
    --camera         the camera description (protocol/README.md §5)
    --zmq-pub        also publish every event on a ZeroMQ PUB socket, e.g.
                     tcp://*:5560 (env BASAR_ZMQ_PUB does the same)

Events go to stdout, one JSON object per line; logs go to stderr.
Exit codes: 0 clean session, 1 the session failed, 2 bad configuration.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => match parse_serve(&args[1..]) {
            Ok(config) => ExitCode::from(serve::run(config)),
            Err(message) => {
                eprintln!("basar-core: {message}\n\n{USAGE}");
                ExitCode::from(2)
            }
        },
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse_serve(args: &[String]) -> Result<serve::Config, String> {
    let mut socket = None;
    let mut camera = None;
    let mut zmq_pub = std::env::var("BASAR_ZMQ_PUB")
        .ok()
        .filter(|s| !s.is_empty());
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--frame-socket" => socket = Some(PathBuf::from(value()?)),
            "--camera" => camera = Some(PathBuf::from(value()?)),
            "--zmq-pub" => zmq_pub = Some(value()?),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(serve::Config {
        frame_socket: socket.ok_or("--frame-socket is required")?,
        camera: camera.ok_or("--camera is required")?,
        zmq_pub,
    })
}
