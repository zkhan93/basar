//! The loop the faces and objects nodes share: frames in, checked, gated,
//! detected, tracked, reported. Included by both binaries with `#[path]` —
//! one copy of the loop, two nodes that each name their model.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use basar::camera::Camera;
use basar::event::{Event, Health};
use basar::frame::Frame;
use basar::gate::Gate;
use basar::health::Stats;
use basar::node::{self, Events};
use basar::report;
use basar::track::{Detection, Tracker};
use dora_node_api::{DoraNode, Event as Dora};

const HEALTH_EVERY: Duration = Duration::from_secs(2);

/// What a node passes to the shared loop.
pub struct Args {
    pub name: &'static str,
    pub camera: String,
    pub models: String,
    pub onnxruntime: String,
    pub threads: usize,
    pub threshold: f32,
    /// `--look-on-motion`: analyse only when the gate says so (§3.3).
    pub gated: bool,
    /// `--max-fps`: never analyse more often than this (0: no cap).
    pub max_fps: f64,
    /// `--detect-scale`: run the detector on a frame scaled by this (faces).
    pub detect_scale: f64,
    /// `--look-while-tracking`: every frame (up to `--max-fps`) while a
    /// track is live, not once a second (hands).
    pub follow: bool,
    /// `--fingerprint-every`: seconds between a face track's fingerprints
    /// (faces).
    pub fingerprint_every: f64,
    /// `--crops`: send each fingerprinted face on the `crop` output (faces);
    /// off unless the dataflow declares that output.
    pub crops: bool,
}

/// What one analysed frame's tracking came to, for [`Analyser::after`].
// This file is compiled into each node, and each reads only what it needs
// (objects nothing, hands no `appeared`): unread there is not dead here.
#[allow(dead_code)]
pub struct Tracked<'a> {
    /// The track of each detection, in the order `detect` returned them.
    pub tracks: &'a [u64],
    /// Tracks that became real in this frame.
    pub appeared: &'a [u64],
    /// Every settled track alive now: one not in here has not `appeared`.
    pub live: &'a [u64],
}

/// The part that differs: one analysed frame → detections, plus any extra
/// events for the tracks it saw (faces: fingerprints; hands: poses).
pub trait Analyser {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String>;
    fn after(&mut self, _frame: &Frame, _tracked: &Tracked) -> Vec<Event> {
        Vec::new()
    }
    /// Small images to send on outputs of their own, after `after` (faces:
    /// the straightened face each fingerprint was taken from). Never a
    /// stream, and never onto ZeroMQ: only the web node reads them (AD-2).
    fn images(&mut self) -> Vec<Image> {
        Vec::new()
    }
}

/// One image for [`Analyser::images`]: RGB24, sent with its track and frame.
#[allow(dead_code)] // compiled into every analyser; only faces makes them
pub struct Image {
    pub output: &'static str,
    pub track: u64,
    pub captured_ns: u64,
    pub width: u16,
    pub height: u16,
    pub rgb: Vec<u8>,
}

pub fn parse(name: &'static str, threshold: f32, max_fps: f64) -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut a = Args {
        name,
        camera: String::new(),
        models: "../models".into(),
        onnxruntime: String::new(),
        threads: 1,
        threshold,
        gated: false,
        max_fps,
        detect_scale: 1.0,
        follow: false,
        fingerprint_every: 5.0,
        crops: false,
    };
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--camera" => a.camera = value()?,
            "--models" => a.models = value()?,
            "--onnxruntime" => a.onnxruntime = value()?,
            "--threads" => a.threads = value()?.parse().map_err(|_| "--threads: a number")?,
            "--threshold" => a.threshold = value()?.parse().map_err(|_| "--threshold: a number")?,
            "--look-on-motion" => a.gated = true,
            "--look-while-tracking" => a.follow = true,
            "--crops" => a.crops = true,
            "--fingerprint-every" => {
                a.fingerprint_every = value()?
                    .parse()
                    .ok()
                    .filter(|s: &f64| *s > 0.0)
                    .ok_or("--fingerprint-every: seconds, more than 0")?
            }
            "--max-fps" => a.max_fps = value()?.parse().map_err(|_| "--max-fps: a number")?,
            "--detect-scale" => {
                a.detect_scale = value()?
                    .parse()
                    .ok()
                    .filter(|s: &f64| *s > 0.0 && *s <= 1.0)
                    .ok_or("--detect-scale: a number in (0, 1]")?
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    if a.camera.is_empty() || a.onnxruntime.is_empty() {
        return Err("--camera and --onnxruntime are required".into());
    }
    Ok(a)
}

/// Runs the node. `load` builds the analyser once dora and the camera are up,
/// so a missing model is an `error` event like any other configuration error.
pub fn run<A: Analyser>(
    args: Result<Args, String>,
    usage: &str,
    load: impl FnOnce(&Args, &Camera) -> Result<A, String>,
) -> ExitCode {
    let args = match args {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{usage}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("{}: not started by dora? {e}", args.name);
            return ExitCode::from(2);
        }
    };
    let mut events = Events::new(dora, "event");
    let ready = Camera::load(&args.camera).and_then(|camera| {
        let analyser = load(&args, &camera)?;
        Ok((camera, analyser))
    });
    let (camera, mut analyser) = match ready {
        Ok(pair) => pair,
        Err(message) => {
            events.publish(&Event::Error { message });
            return ExitCode::from(2);
        }
    };
    events.source.camera = camera.id.clone();
    events.publish(&Event::Ready {
        resolution: [camera.width, camera.height],
    });

    let started = Instant::now();
    let mut gate = Gate::new(args.gated, args.max_fps).following(args.follow);
    let mut tracker = Tracker::new();
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    loop {
        let wait = next_health.saturating_duration_since(Instant::now());
        match inputs.recv_timeout(wait) {
            None | Some(Dora::Stop(_)) => break,
            Some(Dora::Input { id, metadata, data }) if id.as_str() == "frame" => {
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
                if !gate.look(Instant::now(), tracker.live() > 0) {
                    continue;
                }
                stats.analysed();
                let detections = match analyser.detect(&frame) {
                    Ok(d) => d,
                    Err(message) => {
                        events.publish(&Event::Error { message });
                        return ExitCode::from(1);
                    }
                };
                let t = started.elapsed().as_secs_f64();
                let (tracks, changes) = tracker.update(&detections, t, |b| {
                    let (_, azimuth, elevation) = report::place(&camera, b);
                    (azimuth, elevation)
                });
                let appeared: Vec<u64> = changes
                    .iter()
                    .filter_map(|c| match c {
                        basar::track::Change::Appeared { track, .. } => Some(*track),
                        _ => None,
                    })
                    .collect();
                let mut out = report::events(&camera, frame.captured_ns, &detections, &changes);
                let live = tracker.live_ids();
                let tracked = Tracked {
                    tracks: &tracks,
                    appeared: &appeared,
                    live: &live,
                };
                out.extend(analyser.after(&frame, &tracked));
                for e in &out {
                    events.publish(e);
                }
                for img in analyser.images() {
                    if let Err(e) = node::send_image(
                        &mut events.node,
                        img.output,
                        (img.width, img.height, img.track, img.captured_ns),
                        img.rgb,
                    ) {
                        eprintln!("{}: {e}", args.name);
                    }
                }
                if out.iter().any(|e| !matches!(e, Event::Disappeared { .. })) {
                    stats.latency(frame.captured_ns);
                }
            }
            Some(Dora::Input { data, .. }) => {
                // The motion node's events: any `motion` opens the gate.
                if let Ok(text) = <&str>::try_from(&data) {
                    if text.contains("\"type\":\"motion\"") {
                        gate.motion(Instant::now());
                    }
                }
            }
            Some(_) => {}
        }
        if Instant::now() >= next_health {
            events.publish(&Event::Health(Health {
                tracks: Some(tracker.live_ids()),
                ..stats.report()
            }));
            next_health += HEALTH_EVERY;
        }
    }
    events.publish(&Event::Health(Health {
        tracks: Some(tracker.live_ids()),
        ..stats.report()
    }));
    events.publish(&Event::Bye);
    ExitCode::SUCCESS
}
