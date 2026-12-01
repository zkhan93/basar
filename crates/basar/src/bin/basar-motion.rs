//! `basar-motion` — the motion analyser as a dora node.
//!
//! ```text
//! inputs:  frame   (from the camera node, queue_size: 1)
//! outputs: event   ready · motion · health every 2 s · error · bye
//! args:    --camera <camera.json>
//! ```
//!
//! One loop: a frame in, checked, compared with the last one, maybe a
//! `motion` out. dora keeps only the newest frame while this node is busy
//! (protocol/README.md §2.2), so the loop never falls behind — it skips.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use basar::camera::Camera;
use basar::event::Event;
use basar::health::Stats;
use basar::motion::{self, Motion};
use basar::node::{self, Events};
use dora_node_api::{DoraNode, Event as Dora};

const HEALTH_EVERY: Duration = Duration::from_secs(2);
const USAGE: &str = "basar-motion --camera <camera.json>  (run by dora; see protocol/README.md)";

fn main() -> ExitCode {
    let camera_path = match parse_args() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("basar-motion: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-motion: not started by dora? {e}");
            return ExitCode::from(2);
        }
    };
    let mut events = Events::new(dora, "event");

    // A node that cannot say where things are must not run (§3.2: exit 2).
    let camera = match Camera::load(&camera_path) {
        Ok(c) => c,
        Err(message) => {
            events.publish(&Event::Error { message });
            return ExitCode::from(2);
        }
    };
    events.source.camera = camera.id.clone();
    events.publish(&Event::Ready {
        resolution: [camera.width, camera.height],
    });

    let mut motion = Motion::new(&camera);
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    loop {
        let wait = next_health.saturating_duration_since(Instant::now());
        match inputs.recv_timeout(wait) {
            None | Some(Dora::Stop(_)) => break,
            Some(Dora::Input { metadata, data, .. }) => {
                let frame = node::header(&metadata.parameters)
                    .and_then(|h| h.check(node::pixels(&data)?, &camera));
                let frame = match frame {
                    Ok(f) => f,
                    Err(message) => {
                        events.publish(&Event::Error { message });
                        return ExitCode::from(1);
                    }
                };
                stats.frame(frame.seq);
                if let Some(change) = motion.next(&frame) {
                    events.publish(&motion::event(&camera, frame.captured_ns, &change));
                    stats.latency(frame.captured_ns);
                }
            }
            // A timeout arrives as an `Error` event; anything else is dora
            // housekeeping (an input closing, an upstream restart).
            Some(_) => {}
        }
        if Instant::now() >= next_health {
            events.publish(&Event::Health(stats.report()));
            next_health += HEALTH_EVERY;
        }
    }

    // A clean end: the final health, then bye.
    events.publish(&Event::Health(stats.report()));
    events.publish(&Event::Bye);
    ExitCode::SUCCESS
}

fn parse_args() -> Result<String, String> {
    let mut args = std::env::args().skip(1);
    let mut camera = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--camera" => camera = Some(args.next().ok_or("--camera needs a value")?),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    camera.ok_or_else(|| "--camera is required".into())
}
