//! `basar-gestures` — registered hand gestures, behind a wake pose.
//!
//! ```text
//! inputs:  hands    (hands/event: hand_pose, disappeared, health)
//!          faces    (optional: faces/event: appeared, moved, disappeared)
//!          people   (optional: people/event: people, identified)
//! outputs: event    ready · gestures · gesture_armed · gesture
//!                   · gesture_disarmed · health · error · bye
//! args:    --camera <camera.json> [--gestures ../gestures] [--threshold 0.35]
//!          [--hand right|left|any] [--people anyone|registered] [--wake-hold 1.0]
//! ```
//!
//! No model and no frames: it reads the hands node's `hand_pose` events and
//! matches each hand's pose — and, once armed, its movement (swipes) —
//! against the gestures in `--gestures`, one JSON
//! file per gesture (`gesture.rs` says how). Gestures are registered and
//! removed by adding and deleting those files — `tools/gestures.py record`
//! and `remove` — and the folder is read again whenever it changes, so
//! that takes effect at once, without restarting anything; a `gestures`
//! event says what is registered now.
//!
//! `--hand right` listens to right hands only (the user's choice,
//! 2026-12-04). A hand's side is its track's majority vote, not each
//! frame's guess: side-on, the landmark model called one right hand "left"
//! in a quarter of its frames (140 of 528, logged). The events carry that
//! voted side too.
//!
//! **Whose hand** (AD-16). With the faces and people inputs, each hand is
//! linked to the nearest face within arm's reach ([`REACH`] face widths),
//! and the events say which face and who that is (`face`, `person`).
//! `--people registered` arms only for a hand linked to a registered person
//! — a child's swipe is not the user's (the user, 2026-12-05) — and, until
//! anyone is registered, for everyone, so a fresh install is not dead.
//! No face in view, or one not registered: it does not arm. Once armed, the
//! hand keeps its turn even if its face turns away.
//!
//! What a gesture *means* is not decided here (AD-2): `gesture` says which
//! one, by which hand, from where; the robot decides what to do about it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use basar::camera::Camera;
use basar::event::Event;
use basar::folder::{self, Signature};
use basar::gesture::{self, Decision, Gesture, Library, Recogniser, Role, ARMED_S};
use basar::health::{clock_ns, Stats};
use basar::node::Events;
use dora_node_api::{DoraNode, Event as Dora};
use serde_json::Value;

const HEALTH_EVERY: Duration = Duration::from_secs(2);
const RELOAD_EVERY: Duration = Duration::from_secs(1);
const USAGE: &str = "basar-gestures --camera <camera.json> [--gestures ../gestures] \
[--threshold 0.35] [--hand right|left|any] [--people anyone|registered] [--wake-hold s]";
/// A hand is someone's if it is within this many of their face widths of
/// their face's centre: an arm is about five face widths long (a face is
/// ~15 cm across, shoulder to fingertip ~70 cm), and the hand of the person
/// beside them is usually nearer their own face.
const REACH: f64 = 5.0;

/// The latest pose facts of a hand, for the events a decision becomes.
struct Seen {
    captured_ns: u64,
    side: String,
    azimuth: f64,
    elevation: f64,
    face: Option<u64>,
    person: Option<String>,
}

/// The faces in view and who they are, from the faces and people nodes.
#[derive(Default)]
struct Owners {
    /// Face track → its box (0–1 of the image).
    boxes: HashMap<u64, [f64; 4]>,
    /// Face track → who the people node says it is (`None`: no one registered).
    names: HashMap<u64, Option<String>>,
    /// How many people are registered (`None`: no people node heard from).
    registered: Option<usize>,
}

impl Owners {
    /// The face a hand box (0–1) belongs to: the nearest face centre within
    /// [`REACH`] of that face's widths, measured in pixels.
    fn face_of(&self, hand: [f64; 4], w: f64, h: f64) -> Option<u64> {
        let (hx, hy) = ((hand[0] + hand[2]) / 2.0 * w, (hand[1] + hand[3]) / 2.0 * h);
        self.boxes
            .iter()
            .filter_map(|(&track, b)| {
                let (fx, fy) = ((b[0] + b[2]) / 2.0 * w, (b[1] + b[3]) / 2.0 * h);
                let width = ((b[2] - b[0]) * w).max(1.0);
                let reach = (hx - fx).hypot(hy - fy) / width;
                (reach <= REACH).then_some((track, reach))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(track, _)| track)
    }

    fn person(&self, face: Option<u64>) -> Option<String> {
        face.and_then(|f| self.names.get(&f).cloned().flatten())
    }
}

fn bbox(v: &Value) -> Option<[f64; 4]> {
    let a = v.as_array()?;
    Some([
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
        a.get(3)?.as_f64()?,
    ])
}

/// Reads every gesture file; a broken one is reported and skipped, never
/// fatal — one bad recording must not stop the others.
fn load(dir: &Path, threshold: f64, wake_hold: f64) -> (Library, Vec<String>) {
    let mut lib = Library {
        gestures: Vec::new(),
        threshold,
        wake_hold,
    };
    let mut problems = Vec::new();
    for (path, text) in folder::read_all(dir) {
        match text.and_then(|t| Gesture::from_json(&t)) {
            Ok(g) => lib.gestures.push(g),
            Err(e) => problems.push(format!("gesture file {}: {e}", path.display())),
        }
    }
    let wakes: Vec<String> = lib
        .gestures
        .iter()
        .filter(|g| g.role == Role::Wake)
        .map(|g| g.name.clone())
        .collect();
    if wakes.len() > 1 {
        // Keep the first (by file name), demote the rest: two wake gestures
        // would make "which one woke it" ambiguous for nothing.
        problems.push(format!(
            "more than one wake gesture {wakes:?}; using {:?}",
            wakes[0]
        ));
        for g in lib
            .gestures
            .iter_mut()
            .filter(|g| g.role == Role::Wake)
            .skip(1)
        {
            g.role = Role::Command;
        }
    }
    (lib, problems)
}

fn main() -> ExitCode {
    let (camera_path, dir, threshold, hand, only_registered, wake_hold) = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("basar-gestures: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-gestures: not started by dora? {e}");
            return ExitCode::from(2);
        }
    };
    let mut events = Events::new(dora, "event");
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
            message: format!("gestures folder {}: {e}", dir.display()),
        });
        return ExitCode::from(2);
    }

    let (w, h) = (camera.width as f64, camera.height as f64);
    let mut lib = Library::default();
    let mut sig: Option<Signature> = None;
    let mut recogniser = Recogniser::default();
    let mut seen: HashMap<u64, Seen> = HashMap::new();
    // Each track's votes: (right, left).
    let mut votes: HashMap<u64, (u32, u32)> = HashMap::new();
    let mut owners = Owners::default();
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    let mut next_reload = Instant::now();
    loop {
        if Instant::now() >= next_reload {
            let now_sig = folder::signature(&dir);
            if sig.as_ref() != Some(&now_sig) {
                let (fresh, problems) = load(&dir, threshold, wake_hold);
                for message in problems {
                    events.publish(&Event::Error { message });
                }
                // A changed library starts afresh: a half-held pose may now
                // mean something else, or nothing.
                if let Some(track) = recogniser.armed() {
                    publish(&mut events, &mut stats, &seen, recogniser.lost(track));
                }
                recogniser = Recogniser::default();
                lib = fresh;
                events.publish(&Event::Gestures {
                    wake: lib.wake().map(|g| g.name.clone()),
                    commands: lib.commands().map(|g| g.name.clone()).collect(),
                });
                eprintln!(
                    "basar-gestures: {} gestures, wake {:?}",
                    lib.gestures.len(),
                    lib.wake().map(|g| &g.name)
                );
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
            Some(Dora::Input { id, data, .. }) => {
                let Ok(text) = <&str>::try_from(&data) else {
                    continue;
                };
                let Ok(e) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                // Faces and people only tell us whose hands are whose.
                if id.as_str() != "hands" {
                    on_owner(&e, &mut owners);
                    continue;
                }
                let decisions = match e["type"].as_str() {
                    Some("hand_pose") => on_pose(
                        &e,
                        &lib,
                        &mut recogniser,
                        &mut seen,
                        &mut votes,
                        Filter {
                            hand: hand.as_deref(),
                            only_registered,
                            owners: &owners,
                        },
                        (w, h),
                    ),
                    Some("disappeared") => match e["track"].as_u64() {
                        Some(track) => {
                            let d = recogniser.lost(track);
                            seen.remove(&track);
                            votes.remove(&track);
                            d
                        }
                        None => Vec::new(),
                    },
                    Some("health") => match (e["tracks"].as_array(), recogniser.armed()) {
                        // The armed hand is not alive any more by its node's
                        // count: its `disappeared` was lost (§3.2).
                        (Some(ids), Some(armed))
                            if !ids.iter().any(|v| v.as_u64() == Some(armed)) =>
                        {
                            recogniser.lost(armed)
                        }
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                publish(&mut events, &mut stats, &seen, decisions);
            }
            Some(_) => {}
        }
        let timeouts = recogniser.tick(clock_ns() as f64 / 1e9);
        publish(&mut events, &mut stats, &seen, timeouts);
        if Instant::now() >= next_health {
            events.publish(&Event::Health(stats.report()));
            next_health += HEALTH_EVERY;
        }
    }
    events.publish(&Event::Health(stats.report()));
    events.publish(&Event::Bye);
    ExitCode::SUCCESS
}

fn on_owner(e: &Value, owners: &mut Owners) {
    match e["type"].as_str() {
        Some("appeared" | "moved") if e["label"] == "face" => {
            if let (Some(track), Some(b)) = (e["track"].as_u64(), bbox(&e["box"])) {
                owners.boxes.insert(track, b);
            }
        }
        Some("disappeared") if e["label"] == "face" => {
            if let Some(track) = e["track"].as_u64() {
                owners.boxes.remove(&track);
                owners.names.remove(&track);
            }
        }
        Some("identified") => {
            if let Some(track) = e["track"].as_u64() {
                owners
                    .names
                    .insert(track, e["person"].as_str().map(str::to_string));
            }
        }
        Some("people") => {
            owners.registered = e["names"].as_array().map(Vec::len);
        }
        _ => {}
    }
}

/// Whose hands may arm it.
struct Filter<'a> {
    hand: Option<&'a str>,
    only_registered: bool,
    owners: &'a Owners,
}

fn on_pose(
    e: &Value,
    lib: &Library,
    recogniser: &mut Recogniser,
    seen: &mut HashMap<u64, Seen>,
    votes: &mut HashMap<u64, (u32, u32)>,
    filter: Filter,
    (w, h): (f64, f64),
) -> Vec<Decision> {
    let (Some(track), Some(captured_ns), Some(points)) = (
        e["track"].as_u64(),
        e["captured_ns"].as_u64(),
        gesture::landmarks(&e["landmarks"]),
    ) else {
        return Vec::new();
    };
    let side = e["side"].as_str().unwrap_or("right").to_string();
    let Some(obs) = gesture::observe(&points, &side, w, h) else {
        return Vec::new();
    };
    let v = votes.entry(track).or_insert((0, 0));
    if side == "left" {
        v.1 += 1;
    } else {
        v.0 += 1;
    }
    let voted = if v.1 > v.0 { "left" } else { "right" };
    let face = bbox(&e["box"]).and_then(|b| filter.owners.face_of(b, w, h));
    let person = filter.owners.person(face);
    seen.insert(
        track,
        Seen {
            captured_ns,
            side: voted.to_string(),
            azimuth: e["azimuth"].as_f64().unwrap_or(0.0),
            elevation: e["elevation"].as_f64().unwrap_or(0.0),
            face,
            person: person.clone(),
        },
    );
    let t = captured_ns as f64 / 1e9;
    // The other hand is not listened to — unless it is the armed one, whose
    // vote may waver mid-swipe without ending what it started.
    // Nobody registered yet (or no people node): anyone may.
    let stranger = filter.only_registered
        && filter.owners.registered.is_some_and(|n| n > 0)
        && person.is_none();
    if (filter.hand.is_some_and(|want| want != voted) || stranger)
        && recogniser.armed() != Some(track)
    {
        return recogniser.tick(t);
    }
    recogniser.pose(lib, track, &obs, t)
}

fn publish(
    events: &mut Events,
    stats: &mut Stats,
    seen: &HashMap<u64, Seen>,
    decisions: Vec<Decision>,
) {
    for d in decisions {
        let event = match d {
            Decision::Armed { track, wake } => {
                let s = &seen[&track];
                stats.latency(s.captured_ns);
                Event::GestureArmed {
                    captured_ns: s.captured_ns,
                    track,
                    side: s.side.clone(),
                    wake,
                    azimuth: s.azimuth,
                    elevation: s.elevation,
                    armed_s: ARMED_S,
                    face: s.face,
                    person: s.person.clone(),
                }
            }
            Decision::Gesture {
                track,
                name,
                kind,
                distance,
                travel,
                held_s,
            } => {
                let s = &seen[&track];
                stats.latency(s.captured_ns);
                Event::Gesture {
                    captured_ns: s.captured_ns,
                    track,
                    side: s.side.clone(),
                    name,
                    kind,
                    distance,
                    travel,
                    held_s,
                    azimuth: s.azimuth,
                    elevation: s.elevation,
                    face: s.face,
                    person: s.person.clone(),
                }
            }
            Decision::Disarmed { track, reason } => Event::GestureDisarmed { track, reason },
        };
        events.publish(&event);
    }
}

type Args = (String, String, f64, Option<String>, bool, f64);

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut camera, mut dir, mut threshold, mut hand, mut only_registered, mut wake_hold) = (
        None,
        "../gestures".to_string(),
        gesture::THRESHOLD,
        None,
        false,
        gesture::WAKE_HOLD_S,
    );
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--camera" => camera = Some(value()?),
            "--gestures" => dir = value()?,
            "--threshold" => threshold = value()?.parse().map_err(|_| "--threshold: a number")?,
            "--hand" => {
                hand = match value()?.as_str() {
                    "any" => None,
                    s @ ("right" | "left") => Some(s.to_string()),
                    _ => return Err("--hand: right, left or any".into()),
                }
            }
            "--people" => {
                only_registered = match value()?.as_str() {
                    "anyone" => false,
                    "registered" => true,
                    _ => return Err("--people: anyone or registered".into()),
                }
            }
            "--wake-hold" => {
                wake_hold = value()?
                    .parse()
                    .ok()
                    .filter(|s: &f64| *s > 0.0)
                    .ok_or("--wake-hold: seconds, more than 0")?
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok((
        camera.ok_or("--camera is required")?,
        dir,
        threshold,
        hand,
        only_registered,
        wake_hold,
    ))
}
