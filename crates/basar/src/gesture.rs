//! Gestures: held hand poses, matched against ones the user recorded, behind
//! a wake pose (PLAN.md phase C).
//!
//! Pure — poses in, decisions out, time passed in as seconds — so all of it
//! is tested without a camera; `basar-gestures` is the dora side.
//!
//! **Matching.** A pose is the 21 points of a `hand_pose` event, made
//! comparable: the wrist at the origin, scaled by the size of the palm (so
//! near and far hands match), and a left hand mirrored (so a gesture
//! recorded with one hand is recognised with either). Not rotated: which way
//! a hand points is part of the gesture — thumbs up is not thumbs down.
//! Two poses are as far apart as their points are on average, in palm
//! sizes, compared both ways round (one mirrored): the landmark model's
//! left-or-right is unreliable for a hand seen edge-on — the user's wake
//! pose is an open hand side-on to a camera beside the desk (2026-12-03) —
//! and a wrong guess mirrored the pose away from its recording. The cost:
//! a pose and its mirror image are one gesture (pointing left is pointing
//! right); no gesture so far needed them apart; a pose matches a gesture when it is within `threshold` of the
//! nearest of that gesture's recorded examples, and nearer to it than to
//! any other gesture.
//!
//! **Swipes** are the other kind of command: once armed, the hand that woke
//! it moves sideways (or up, or down) by [`SWIPE_PALMS`] palm sizes within
//! [`SWIPE_WINDOW_S`], mostly in one direction. They are defined by their
//! direction, not by its shape — a movement varies in speed and length every
//! time, and examples would teach less than the rule does. Directions are
//! the person's own *if they face the camera*: their right is `right`, the
//! image's left (the camera is not mirrored). Someone side-on to the camera
//! shows the direction instead (`tools/gestures.py record-swipe`), which
//! stores whichever of these names that movement is in the image. (The
//! user's design: open palm held, then a move left or right, 2026-12-03.)
//!
//! **Wake, then command** (the user's design, 2026-12-03). Idle: only the
//! wake gesture counts, held [`WAKE_HOLD_S`]. Then armed for [`ARMED_S`]:
//! only commands count, only from the hand that woke it, held
//! [`COMMAND_HOLD_S`]. A command, the time running out, or that hand
//! disappearing ends it. A hand passing through a pose on its way elsewhere
//! is not a gesture: it must be held, and a single frame never counts.

use std::collections::HashMap;

use serde_json::Value;

/// The default; `Library::wake_hold` is what counts (`--wake-hold`). 1.0 s,
/// then 0.5 and 0.3 when the user found arming slow (2026-12-03, -04), and
/// back to 1.0 when a resting hand armed it unasked (2026-12-05): the
/// shorter the hold, the more a hand merely passing near the pose counts.
pub const WAKE_HOLD_S: f64 = 1.0;
pub const COMMAND_HOLD_S: f64 = 0.4;
pub const ARMED_S: f64 = 4.0;
/// After a command, the wake gesture is ignored this long, so a hand that
/// goes back to the wake pose does not re-arm at once.
pub const COOLDOWN_S: f64 = 1.0;
/// A hold survives frames that miss the pose for this long (a flicker of
/// the landmarks, a dropped frame).
const GRACE_S: f64 = 0.25;
/// Default match threshold, in palm sizes (mean point distance).
pub const THRESHOLD: f64 = 0.35;
/// A swipe: this many palm sizes of travel… Was 1.5: side-on to the
/// camera, the user's natural wave measured 1.3–1.4 again and again
/// (2026-12-04). It is only looked for while armed, so a shorter move
/// costs little in misfires.
pub const SWIPE_PALMS: f64 = 1.0;
/// …within this long…
pub const SWIPE_WINDOW_S: f64 = 1.0;
/// …at least this many times more along its direction than across it.
const SWIPE_STRAIGHTNESS: f64 = 2.0;

/// A pose made comparable: 21 points, wrist at the origin, palm-sized.
pub type Pose = [(f64, f64); 21];

/// The comparable pose from a `hand_pose`'s landmarks (0–1 of the image),
/// the image's size (so x and y are in the same units), and the side.
pub fn normalise(landmarks: &[[f64; 3]], side: &str, width: f64, height: f64) -> Option<Pose> {
    if landmarks.len() != 21 {
        return None;
    }
    let p = |i: usize| (landmarks[i][0] * width, landmarks[i][1] * height);
    let (ox, oy) = p(0);
    let dist = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    // The palm's size: wrist to each finger's base, and across the knuckles —
    // an average, so one foreshortened bone does not swing it.
    let palm = ([5, 9, 13, 17]
        .iter()
        .map(|&i| dist(p(0), p(i)))
        .sum::<f64>()
        + dist(p(5), p(17)))
        / 5.0;
    if palm < 1e-6 {
        return None;
    }
    let mirror = if side == "left" { -1.0 } else { 1.0 };
    Some(std::array::from_fn(|i| {
        let (x, y) = p(i);
        (mirror * (x - ox) / palm, (y - oy) / palm)
    }))
}

/// A hand at one moment, as the recogniser needs it: its comparable pose,
/// and where its palm is in the image and how big (pixels) — for swipes.
#[derive(Debug, Clone)]
pub struct Observation {
    pub pose: Pose,
    pub centre: (f64, f64),
    pub palm: f64,
}

/// An [`Observation`] from a `hand_pose`'s landmarks.
pub fn observe(landmarks: &[[f64; 3]], side: &str, width: f64, height: f64) -> Option<Observation> {
    let pose = normalise(landmarks, side, width, height)?;
    let p = |i: usize| (landmarks[i][0] * width, landmarks[i][1] * height);
    // The palm's centre: the wrist and the four finger bases, which move
    // with the hand but not with the fingers.
    let palm_points = [0usize, 5, 9, 13, 17];
    let (cx, cy) = palm_points
        .iter()
        .fold((0.0, 0.0), |a, &i| (a.0 + p(i).0, a.1 + p(i).1));
    let n = palm_points.len() as f64;
    let dist = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let palm = ([5, 9, 13, 17]
        .iter()
        .map(|&i| dist(p(0), p(i)))
        .sum::<f64>()
        + dist(p(5), p(17)))
        / 5.0;
    Some(Observation {
        pose,
        centre: (cx / n, cy / n),
        palm,
    })
}

/// Which way a swipe goes, in the person's own frame (facing the camera).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub fn parse(s: &str) -> Option<Direction> {
        match s {
            "left" => Some(Direction::Left),
            "right" => Some(Direction::Right),
            "up" => Some(Direction::Up),
            "down" => Some(Direction::Down),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Direction::Left => "left",
            Direction::Right => "right",
            Direction::Up => "up",
            Direction::Down => "down",
        }
    }
}

/// `pose` mirrored left to right.
pub fn mirror(pose: &Pose) -> Pose {
    std::array::from_fn(|i| (-pose[i].0, pose[i].1))
}

/// How far a seen pose is from a recorded one: [`distance`], the nearer
/// of the pose as seen and mirrored (see the module's notes on matching).
pub fn match_distance(recorded: &Pose, seen: &Pose) -> f64 {
    distance(recorded, seen).min(distance(recorded, &mirror(seen)))
}

/// Mean distance between corresponding points, in palm sizes.
pub fn distance(a: &Pose, b: &Pose) -> f64 {
    a.iter()
        .zip(b)
        .map(|(p, q)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt())
        .sum::<f64>()
        / 21.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Wake,
    Command,
    /// A pose that is never a gesture — a fist, a relaxed hand — recorded
    /// only to be nearer than the wake pose to what it looks like. With one
    /// pose registered, everything within the threshold was that pose: a
    /// side-on fist armed it (the user, 2026-12-04). Nearest-overall
    /// matching then does the rest; a looser or tighter threshold alone
    /// would trade misses for false arms.
    Ignore,
}

/// What a gesture is: a held pose, or a swipe one way.
#[derive(Debug, Clone)]
pub enum Kind {
    /// Its recorded examples.
    Pose(Vec<Pose>),
    Swipe(Direction),
}

/// One registered gesture: its name, its role, what it is.
#[derive(Debug, Clone)]
pub struct Gesture {
    pub name: String,
    pub role: Role,
    pub kind: Kind,
}

impl Gesture {
    /// From a gesture file (`gestures/<name>.json`, written by
    /// `tools/gestures.py record`): raw `hand_pose` landmarks, normalised
    /// here, so the file keeps what was seen, not how it was compared.
    pub fn from_json(text: &str) -> Result<Gesture, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
        let name = v["name"].as_str().ok_or("no `name`")?.to_string();
        let role = match v["role"].as_str() {
            Some("wake") => Role::Wake,
            Some("command") | None => Role::Command,
            Some("ignore") => Role::Ignore,
            Some(other) => return Err(format!("`role` is {other:?}, not wake, command or ignore")),
        };
        match v["kind"].as_str() {
            Some("pose") | None => {}
            Some("swipe") => {
                let d = v["direction"].as_str().unwrap_or("");
                let direction = Direction::parse(d)
                    .ok_or_else(|| format!("`direction` {d:?}: left, right, up or down"))?;
                if role != Role::Command {
                    return Err("a swipe is a command: wake and ignore are held poses".into());
                }
                return Ok(Gesture {
                    name,
                    role,
                    kind: Kind::Swipe(direction),
                });
            }
            Some(other) => return Err(format!("`kind` {other:?}: pose or swipe")),
        }
        let size = v["resolution"].as_array().ok_or("no `resolution`")?;
        let (w, h) = (
            size.first()
                .and_then(Value::as_f64)
                .ok_or("bad `resolution`")?,
            size.get(1)
                .and_then(Value::as_f64)
                .ok_or("bad `resolution`")?,
        );
        let mut samples = Vec::new();
        for s in v["samples"].as_array().ok_or("no `samples`")? {
            let side = s["side"].as_str().unwrap_or("right");
            let points =
                landmarks(&s["landmarks"]).ok_or("a sample's landmarks are not 21 points")?;
            samples.push(normalise(&points, side, w, h).ok_or("a sample has no palm")?);
        }
        if samples.is_empty() {
            return Err("no samples".into());
        }
        Ok(Gesture {
            name,
            role,
            kind: Kind::Pose(samples),
        })
    }

    /// The distance to the nearest recorded example; `None` for a swipe.
    fn nearest(&self, pose: &Pose) -> Option<f64> {
        match &self.kind {
            Kind::Pose(samples) => Some(
                samples
                    .iter()
                    .map(|s| match_distance(s, pose))
                    .fold(f64::MAX, f64::min),
            ),
            Kind::Swipe(_) => None,
        }
    }
}

/// `[[x, y, z], …]` from JSON, if it is 21 points.
pub fn landmarks(v: &Value) -> Option<Vec<[f64; 3]>> {
    let points: Vec<[f64; 3]> = v
        .as_array()?
        .iter()
        .map(|p| {
            let a = p.as_array()?;
            Some([
                a.first()?.as_f64()?,
                a.get(1)?.as_f64()?,
                a.get(2).and_then(Value::as_f64).unwrap_or(0.0),
            ])
        })
        .collect::<Option<_>>()?;
    (points.len() == 21).then_some(points)
}

/// The registered gestures.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub gestures: Vec<Gesture>,
    pub threshold: f64,
    /// How long the wake pose must be held, seconds ([`WAKE_HOLD_S`]).
    pub wake_hold: f64,
}

impl Library {
    pub fn wake(&self) -> Option<&Gesture> {
        self.gestures.iter().find(|g| g.role == Role::Wake)
    }

    pub fn commands(&self) -> impl Iterator<Item = &Gesture> {
        self.gestures.iter().filter(|g| g.role == Role::Command)
    }

    /// The gesture of `role` this pose is, and how far it is: the nearest
    /// gesture overall, if it has that role and is within the threshold.
    /// Nearest *overall*, so a pose nearer a command than the wake gesture
    /// never wakes it, however loose the threshold.
    pub fn classify(&self, pose: &Pose, role: Role) -> Option<(&Gesture, f64)> {
        let (g, d) = self
            .gestures
            .iter()
            .filter_map(|g| Some((g, g.nearest(pose)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        (g.role == role && d <= self.threshold).then_some((g, d))
    }

    /// The swipe gesture registered for a direction, if any.
    pub fn swipe(&self, direction: Direction) -> Option<&Gesture> {
        self.gestures
            .iter()
            .find(|g| matches!(g.kind, Kind::Swipe(d) if d == direction))
    }
}

/// What the recogniser decided, for the node to publish.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Armed {
        track: u64,
        wake: String,
    },
    Gesture {
        track: u64,
        name: String,
        /// "pose" or "swipe".
        kind: &'static str,
        /// A pose: how far from its nearest recorded example (palm sizes).
        distance: Option<f64>,
        /// A swipe: how far the palm travelled (palm sizes).
        travel: Option<f64>,
        /// A pose: how long it was held; a swipe: how long the move took.
        held_s: f64,
    },
    Disarmed {
        track: u64,
        reason: &'static str,
    },
}

/// One hand's current hold: which gesture, since when, last matched when.
#[derive(Debug, Clone)]
struct Hold {
    name: String,
    since: f64,
    last: f64,
    distance: f64,
    fired: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Idle { cooldown_until: f64 },
    Armed { track: u64, until: f64 },
}

/// The wake → command state machine over every hand's poses.
#[derive(Debug)]
pub struct Recogniser {
    state: State,
    holds: HashMap<u64, Hold>,
    /// The armed hand's palm since it was armed: (t, centre, palm size),
    /// the last [`SWIPE_WINDOW_S`] of it.
    trail: Vec<(f64, (f64, f64), f64)>,
}

impl Default for Recogniser {
    fn default() -> Self {
        Recogniser {
            state: State::Idle {
                cooldown_until: 0.0,
            },
            holds: HashMap::new(),
            trail: Vec::new(),
        }
    }
}

impl Recogniser {
    pub fn armed(&self) -> Option<u64> {
        match self.state {
            State::Armed { track, .. } => Some(track),
            State::Idle { .. } => None,
        }
    }

    /// One hand at time `t` (seconds).
    pub fn pose(&mut self, lib: &Library, track: u64, obs: &Observation, t: f64) -> Vec<Decision> {
        let mut out = self.tick(t);
        if self.armed() == Some(track) {
            if let Some(d) = self.swipe(lib, track, obs, t) {
                out.push(d);
                return out;
            }
        }
        let pose = &obs.pose;
        let role = match self.state {
            State::Idle { cooldown_until } if t >= cooldown_until => Role::Wake,
            State::Armed { track: armed, .. } if armed == track => Role::Command,
            _ => {
                self.holds.remove(&track);
                return out;
            }
        };
        let hit = lib.classify(pose, role).map(|(g, d)| (g.name.clone(), d));
        let hold = match (hit, self.holds.get_mut(&track)) {
            (Some((name, d)), Some(h)) if h.name == name => {
                h.last = t;
                h.distance = d;
                h
            }
            (Some((name, d)), _) => {
                self.holds.insert(
                    track,
                    Hold {
                        name,
                        since: t,
                        last: t,
                        distance: d,
                        fired: false,
                    },
                );
                self.holds.get_mut(&track).expect("just inserted")
            }
            (None, Some(h)) if t - h.last <= GRACE_S => h,
            (None, _) => {
                self.holds.remove(&track);
                return out;
            }
        };
        let need = if role == Role::Wake {
            lib.wake_hold
        } else {
            COMMAND_HOLD_S
        };
        if hold.fired || hold.last - hold.since < need {
            return out;
        }
        hold.fired = true;
        let (name, distance, held_s) = (hold.name.clone(), hold.distance, hold.last - hold.since);
        match role {
            Role::Wake => {
                self.state = State::Armed {
                    track,
                    until: t + ARMED_S,
                };
                self.trail.clear();
                // The wake pose held on into the armed window is not a command
                // (it cannot be: commands are matched against commands only),
                // but start the command hold afresh.
                self.holds.remove(&track);
                out.push(Decision::Armed { track, wake: name });
            }
            // Never asked for: `classify` returns only the role asked.
            Role::Ignore => {}
            Role::Command => {
                self.state = State::Idle {
                    cooldown_until: t + COOLDOWN_S,
                };
                self.holds.clear();
                out.push(Decision::Gesture {
                    track,
                    name,
                    kind: "pose",
                    distance: Some(distance),
                    travel: None,
                    held_s,
                });
            }
        }
        out
    }

    /// The armed hand's palm moved to `obs.centre`: a swipe, if it went far
    /// enough, straight enough, fast enough, and a swipe is registered that
    /// way.
    fn swipe(&mut self, lib: &Library, track: u64, obs: &Observation, t: f64) -> Option<Decision> {
        self.trail.push((t, obs.centre, obs.palm));
        self.trail.retain(|(when, ..)| t - when <= SWIPE_WINDOW_S);
        let &(t0, (x0, y0), _) = self.trail.first()?;
        let palm = {
            let mut sizes: Vec<f64> = self.trail.iter().map(|s| s.2).collect();
            sizes.sort_by(f64::total_cmp);
            sizes[sizes.len() / 2]
        };
        let (dx, dy) = (obs.centre.0 - x0, obs.centre.1 - y0);
        let (along, across, direction) = if dx.abs() >= dy.abs() {
            // The image's right is the person's left: the camera is not mirrored.
            (
                dx.abs(),
                dy.abs(),
                if dx > 0.0 {
                    Direction::Left
                } else {
                    Direction::Right
                },
            )
        } else {
            (
                dy.abs(),
                dx.abs(),
                if dy < 0.0 {
                    Direction::Up
                } else {
                    Direction::Down
                },
            )
        };
        if palm <= 0.0 || along / palm < SWIPE_PALMS || along < SWIPE_STRAIGHTNESS * across {
            return None;
        }
        let g = lib.swipe(direction)?;
        self.state = State::Idle {
            cooldown_until: t + COOLDOWN_S,
        };
        self.holds.clear();
        self.trail.clear();
        Some(Decision::Gesture {
            track,
            name: g.name.clone(),
            kind: "swipe",
            distance: None,
            travel: Some(along / palm),
            held_s: t - t0,
        })
    }

    /// Time passing at `t`: the armed window may run out.
    pub fn tick(&mut self, t: f64) -> Vec<Decision> {
        if let State::Armed { track, until } = self.state {
            if t >= until {
                self.state = State::Idle {
                    cooldown_until: 0.0,
                };
                self.holds.remove(&track);
                return vec![Decision::Disarmed {
                    track,
                    reason: "timeout",
                }];
            }
        }
        Vec::new()
    }

    /// A hand is gone (its `disappeared`, or missing from its node's health).
    pub fn lost(&mut self, track: u64) -> Vec<Decision> {
        self.holds.remove(&track);
        if self.armed() == Some(track) {
            self.state = State::Idle {
                cooldown_until: 0.0,
            };
            return vec![Decision::Disarmed {
                track,
                reason: "hand lost",
            }];
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up hand, upright, in image fractions at 640×360: the wrist
    /// at (0.5, 0.8), fingers spread above it; `fold` bends the four
    /// fingers down onto the palm (a fist) — `0.0` open, `1.0` closed.
    fn hand(fold: f64, dx: f64) -> Vec<[f64; 3]> {
        let mut l = vec![[0.0; 3]; 21];
        l[0] = [0.5, 0.8, 0.0];
        for (f, base) in [1usize, 5, 9, 13, 17].iter().enumerate() {
            let x = 0.47 + f as f64 * 0.015;
            for j in 0..4 {
                let up = if f == 0 || j == 0 { 1.0 } else { 1.0 - fold };
                let y = 0.7 - (j as f64) * 0.04 * up;
                l[base + j] = [x + dx, y, 0.0];
            }
        }
        l[0][0] += dx;
        l
    }

    fn pose(fold: f64, side: &str) -> Pose {
        normalise(&hand(fold, 0.0), side, 640.0, 360.0).unwrap()
    }

    /// The made-up hand as an observation, moved `dx` across the image.
    fn obs(fold: f64, dx: f64) -> Observation {
        observe(&hand(fold, dx), "right", 640.0, 360.0).unwrap()
    }

    fn lib() -> Library {
        Library {
            gestures: vec![
                Gesture {
                    name: "open".into(),
                    role: Role::Wake,
                    kind: Kind::Pose(vec![pose(0.0, "right")]),
                },
                Gesture {
                    name: "fist".into(),
                    role: Role::Command,
                    kind: Kind::Pose(vec![pose(1.0, "right")]),
                },
            ],
            threshold: THRESHOLD,
            // The tests' timings were written for a 0.3 s hold.
            wake_hold: 0.3,
        }
    }

    #[test]
    fn a_pose_is_the_same_anywhere_in_the_frame_and_at_any_size() {
        let here = pose(0.0, "right");
        let there = normalise(&hand(0.0, 0.2), "right", 640.0, 360.0).unwrap();
        assert!(distance(&here, &there) < 1e-9);
        let bigger: Vec<[f64; 3]> = hand(0.0, 0.0)
            .iter()
            .map(|p| [0.5 + (p[0] - 0.5) * 2.0, 0.8 + (p[1] - 0.8) * 2.0, 0.0])
            .collect();
        let big = normalise(&bigger, "right", 640.0, 360.0).unwrap();
        assert!(distance(&here, &big) < 1e-9, "scaled by the palm");
    }

    #[test]
    fn a_left_hand_is_mirrored_onto_a_right_one() {
        let left: Vec<[f64; 3]> = hand(0.0, 0.0)
            .iter()
            .map(|p| [1.0 - p[0], p[1], 0.0])
            .collect();
        let l = normalise(&left, "left", 640.0, 360.0).unwrap();
        assert!(distance(&l, &pose(0.0, "right")) < 1e-9);
    }

    #[test]
    fn a_hand_called_the_wrong_side_still_matches() {
        // A right hand the landmark model calls left is mirrored by
        // `normalise`; matching compares the mirror image too.
        let wrong = normalise(&hand(0.0, 0.0), "left", 640.0, 360.0).unwrap();
        assert!(distance(&pose(0.0, "right"), &wrong) > THRESHOLD);
        assert_eq!(lib().classify(&wrong, Role::Wake).unwrap().0.name, "open");
    }

    #[test]
    fn an_ignore_pose_nearer_than_the_wake_pose_does_not_wake() {
        let only_open = Library {
            gestures: vec![lib().gestures[0].clone()],
            threshold: 1.0,
            wake_hold: 0.3,
        };
        let half = pose(0.5, "right");
        assert!(
            only_open.classify(&half, Role::Wake).is_some(),
            "loose: wakes"
        );
        let mut l = only_open.clone();
        l.gestures.push(Gesture {
            name: "relaxed".into(),
            role: Role::Ignore,
            kind: Kind::Pose(vec![pose(0.6, "right")]),
        });
        assert!(l.classify(&half, Role::Wake).is_none());
        assert!(l.classify(&half, Role::Command).is_none());
        assert!(l.classify(&pose(0.0, "right"), Role::Wake).is_some());
    }

    #[test]
    fn open_and_fist_are_told_apart_and_roles_are_kept() {
        let l = lib();
        assert_eq!(
            l.classify(&pose(0.0, "right"), Role::Wake).unwrap().0.name,
            "open"
        );
        assert!(
            l.classify(&pose(0.0, "right"), Role::Command).is_none(),
            "open is not a command"
        );
        assert_eq!(
            l.classify(&pose(1.0, "right"), Role::Command)
                .unwrap()
                .0
                .name,
            "fist"
        );
        assert!(
            l.classify(&pose(1.0, "right"), Role::Wake).is_none(),
            "nearer the fist than the wake"
        );
    }

    /// Feeds one pose every 1/15 s from `t0` for `secs`.
    fn feed(
        r: &mut Recogniser,
        l: &Library,
        track: u64,
        p: &Observation,
        t0: f64,
        secs: f64,
    ) -> Vec<Decision> {
        let mut out = Vec::new();
        let mut t = t0;
        while t < t0 + secs {
            out.extend(r.pose(l, track, p, t));
            t += 1.0 / 15.0;
        }
        out
    }

    #[test]
    fn wake_held_briefly_arms_then_a_held_command_fires_once() {
        let (l, mut r) = (lib(), Recogniser::default());
        assert!(
            feed(&mut r, &l, 7, &obs(0.0, 0.0), 0.0, 0.2).is_empty(),
            "not held long enough"
        );
        let armed = feed(&mut r, &l, 7, &obs(0.0, 0.0), 0.2, 0.2);
        assert_eq!(
            armed,
            vec![Decision::Armed {
                track: 7,
                wake: "open".into()
            }]
        );
        let fired = feed(&mut r, &l, 7, &obs(1.0, 0.0), 0.5, 1.0);
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert!(matches!(&fired[0], Decision::Gesture { name, track: 7, .. } if name == "fist"));
        assert_eq!(r.armed(), None);
    }

    #[test]
    fn a_command_without_the_wake_pose_does_nothing() {
        let (l, mut r) = (lib(), Recogniser::default());
        assert!(feed(&mut r, &l, 7, &obs(1.0, 0.0), 0.0, 3.0).is_empty());
    }

    #[test]
    fn only_the_hand_that_woke_it_can_command() {
        let (l, mut r) = (lib(), Recogniser::default());
        feed(&mut r, &l, 7, &obs(0.0, 0.0), 0.0, 1.2);
        assert!(
            feed(&mut r, &l, 8, &obs(1.0, 0.0), 1.2, 1.0).is_empty(),
            "another hand"
        );
        assert_eq!(r.armed(), Some(7));
    }

    #[test]
    fn armed_runs_out_and_a_lost_hand_disarms() {
        let (l, mut r) = (lib(), Recogniser::default());
        feed(&mut r, &l, 7, &obs(0.0, 0.0), 0.0, 1.2);
        assert_eq!(
            r.tick(1.2 + ARMED_S + 0.1),
            vec![Decision::Disarmed {
                track: 7,
                reason: "timeout"
            }]
        );
        feed(&mut r, &l, 7, &obs(0.0, 0.0), 10.0, 1.2);
        assert_eq!(
            r.lost(7),
            vec![Decision::Disarmed {
                track: 7,
                reason: "hand lost"
            }]
        );
        assert!(r.lost(7).is_empty());
    }

    #[test]
    fn a_flicker_does_not_break_a_hold_but_a_real_change_does() {
        let (l, mut r) = (lib(), Recogniser::default());
        let open = obs(0.0, 0.0);
        let mut out = feed(&mut r, &l, 7, &open, 0.0, 0.5);
        // One frame the landmarks wobble into nothing in particular…
        let odd = obs(0.5, 0.0);
        out.extend(r.pose(&l, 7, &odd, 0.5));
        out.extend(feed(&mut r, &l, 7, &open, 0.57, 0.6));
        assert_eq!(out.len(), 1, "the hold survived one odd frame: {out:?}");
    }

    #[test]
    fn a_gesture_file_loads_and_a_broken_one_says_why() {
        let pts: Vec<Value> = hand(1.0, 0.0)
            .iter()
            .map(|p| serde_json::json!(p))
            .collect();
        let text = serde_json::json!({
            "name": "fist", "role": "command", "kind": "pose", "resolution": [640, 360],
            "samples": [{"side": "right", "landmarks": pts}],
        })
        .to_string();
        let g = Gesture::from_json(&text).unwrap();
        assert_eq!(
            (
                g.name.as_str(),
                g.role,
                matches!(&g.kind, Kind::Pose(s) if s.len() == 1)
            ),
            ("fist", Role::Command, true)
        );
        let err =
            Gesture::from_json(r#"{"name":"x","resolution":[640,360],"samples":[]}"#).unwrap_err();
        assert!(err.contains("no samples"), "{err}");
    }

    fn with_swipes() -> Library {
        let mut l = lib();
        for (name, d) in [("next", Direction::Right), ("back", Direction::Left)] {
            l.gestures.push(Gesture {
                name: name.into(),
                role: Role::Command,
                kind: Kind::Swipe(d),
            });
        }
        l
    }

    /// Arms with the open palm, then moves it `dx` (image fraction) over
    /// `secs`, a pose every 1/15 s.
    fn swipe_after_wake(l: &Library, dx: f64, secs: f64) -> Vec<Decision> {
        let mut r = Recogniser::default();
        feed(&mut r, l, 7, &obs(0.0, 0.0), 0.0, 1.2);
        assert_eq!(r.armed(), Some(7));
        let mut out = Vec::new();
        let steps = (secs * 15.0) as usize;
        for i in 1..=steps {
            let t = 1.2 + i as f64 / 15.0;
            out.extend(r.pose(l, 7, &obs(0.0, dx * i as f64 / steps as f64), t));
        }
        out
    }

    #[test]
    fn moving_to_the_persons_right_is_a_right_swipe_though_it_is_the_images_left() {
        let l = with_swipes();
        // The made-up palm is ~36 px; 0.1 of the width (64 px) is ~1.8 palms.
        let out = swipe_after_wake(&l, -0.1, 0.4);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(matches!(&out[0], Decision::Gesture { name, kind: "swipe", .. } if name == "next"));
        let out = swipe_after_wake(&l, 0.1, 0.4);
        assert!(matches!(&out[0], Decision::Gesture { name, .. } if name == "back"));
    }

    #[test]
    fn a_small_or_slow_drift_is_not_a_swipe() {
        let l = with_swipes();
        assert!(swipe_after_wake(&l, -0.02, 0.4).is_empty(), "under 1 palm");
        // The same distance spread over 3 s never covers 1 palm in 1 s.
        assert!(swipe_after_wake(&l, -0.06, 3.0).is_empty(), "too slow");
    }

    #[test]
    fn a_swipe_without_the_wake_pose_or_unregistered_does_nothing() {
        let l = with_swipes();
        let mut r = Recogniser::default();
        let mut out = Vec::new();
        for i in 0..10 {
            out.extend(r.pose(&l, 7, &obs(1.0, -0.01 * i as f64), i as f64 / 15.0));
        }
        assert!(out.is_empty(), "not armed: {out:?}");
        assert!(
            swipe_after_wake(&lib(), -0.1, 0.4).is_empty(),
            "no swipe registered"
        );
    }

    #[test]
    fn a_swipe_file_loads_and_cannot_be_the_wake() {
        let g =
            Gesture::from_json(r#"{"name":"next","kind":"swipe","direction":"right"}"#).unwrap();
        assert!(matches!(g.kind, Kind::Swipe(Direction::Right)));
        let e = Gesture::from_json(r#"{"name":"x","role":"wake","kind":"swipe","direction":"up"}"#);
        assert!(e.unwrap_err().contains("wake"));
        let e = Gesture::from_json(r#"{"name":"x","kind":"swipe","direction":"sideways"}"#);
        assert!(e.unwrap_err().contains("direction"));
    }
}
