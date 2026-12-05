//! `basar-people` — who a face is, from the people registered (AD-16).
//!
//! ```text
//! inputs:  faces    (faces/event: fingerprint, disappeared)
//! outputs: event    ready · people · identified · health · error · bye
//! args:    --camera <camera.json> [--people ../people] [--threshold 0.45]
//! ```
//!
//! No model and no frames: it compares the faces node's fingerprints with
//! the people in `--people`, one JSON file each (`people.rs` says how),
//! written by `tools/people.py enrol` and removed by `remove`. The folder is
//! read again whenever it changes, and a `people` event says who is
//! registered now. `identified` names a face track — or says it is no one
//! registered — when its first fingerprint comes and when that changes.
//!
//! A node of its own, not a part of the faces node: naming is policy on
//! top of a fact (a fingerprint), and keeping it apart leaves the faces node
//! the same for a consumer that does its own naming (AD-2, AD-16).

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use basar::camera::Camera;
use basar::event::Event;
use basar::folder::{self, Signature};
use basar::health::Stats;
use basar::node::Events;
use basar::people::{self, Faces, Person, Registry};
use dora_node_api::{DoraNode, Event as Dora};
use serde_json::Value;

const HEALTH_EVERY: Duration = Duration::from_secs(2);
const RELOAD_EVERY: Duration = Duration::from_secs(1);
const USAGE: &str = "basar-people --camera <camera.json> [--people ../people] [--threshold 0.45]";

fn load(dir: &std::path::Path, threshold: f64) -> (Registry, Vec<String>) {
    let mut reg = Registry {
        people: Vec::new(),
        threshold,
    };
    let mut problems = Vec::new();
    for (path, text) in folder::read_all(dir) {
        match text.and_then(|t| Person::from_json(&t)) {
            Ok(p) => reg.people.push(p),
            Err(e) => problems.push(format!("person file {}: {e}", path.display())),
        }
    }
    (reg, problems)
}

fn main() -> ExitCode {
    let (camera_path, dir, threshold) = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("basar-people: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-people: not started by dora? {e}");
            return ExitCode::from(2);
        }
    };
    let mut events = Events::new(dora, "event");
    // The camera whose faces these are: for the envelope, like every node.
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
    let dir = PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        events.publish(&Event::Error {
            message: format!("people folder {}: {e}", dir.display()),
        });
        return ExitCode::from(2);
    }

    let mut registry = Registry::default();
    let mut sig: Option<Signature> = None;
    let mut faces = Faces::default();
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    let mut next_reload = Instant::now();
    loop {
        if Instant::now() >= next_reload {
            let now_sig = folder::signature(&dir);
            if sig.as_ref() != Some(&now_sig) {
                let (fresh, problems) = load(&dir, threshold);
                for message in problems {
                    events.publish(&Event::Error { message });
                }
                registry = fresh;
                faces.clear();
                let names: Vec<String> = registry.people.iter().map(|p| p.name.clone()).collect();
                eprintln!("basar-people: {} registered {names:?}", names.len());
                events.publish(&Event::People { names });
                sig = Some(now_sig);
            }
            next_reload = Instant::now() + RELOAD_EVERY;
        }
        let wait = next_health
            .min(next_reload)
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(200));
        match inputs.recv_timeout(wait) {
            None | Some(Dora::Stop(_)) => break,
            Some(Dora::Input { data, .. }) => {
                let Ok(text) = <&str>::try_from(&data) else {
                    continue;
                };
                let Ok(e) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                match e["type"].as_str() {
                    Some("fingerprint") => {
                        let (Some(track), Some(captured_ns), Some(vector)) = (
                            e["track"].as_u64(),
                            e["captured_ns"].as_u64(),
                            e["vector"]
                                .as_array()
                                .map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
                        ) else {
                            continue;
                        };
                        if let Some((person, similarity)) =
                            faces.fingerprint(&registry, track, &vector)
                        {
                            stats.latency(captured_ns);
                            events.publish(&Event::Identified {
                                captured_ns,
                                track,
                                person,
                                similarity,
                            });
                        }
                    }
                    Some("disappeared") => {
                        if let Some(track) = e["track"].as_u64() {
                            faces.gone(track);
                        }
                    }
                    _ => {}
                }
            }
            Some(_) => {}
        }
        if Instant::now() >= next_health {
            events.publish(&Event::Health(stats.report()));
            next_health += HEALTH_EVERY;
        }
    }
    events.publish(&Event::Health(stats.report()));
    events.publish(&Event::Bye);
    ExitCode::SUCCESS
}

fn parse_args() -> Result<(String, String, f64), String> {
    let mut it = std::env::args().skip(1);
    let (mut camera, mut dir, mut threshold) = (None, "../people".to_string(), people::THRESHOLD);
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--camera" => camera = Some(value()?),
            "--people" => dir = value()?,
            "--threshold" => threshold = value()?.parse().map_err(|_| "--threshold: a number")?,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok((camera.ok_or("--camera is required")?, dir, threshold))
}
