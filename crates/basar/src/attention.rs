//! Which motion is news: the moving regions nothing is being followed in.
//!
//! The motion node sees *that* pixels changed; the faces and objects nodes
//! say *what* is there. Joined, most motion is explained — person 1 shifted
//! in their chair — and that movement is already reported on the track
//! (`moved`, with its velocity). What is left is motion over nothing known:
//! something came in at the edge of the view, or is too small or too fast to
//! recognise yet. That is what a robot should turn towards, so it is the one
//! kind of motion worth publishing to the robot (`unexplained_motion`).
//!
//! Pure: events in as JSON, time as seconds; tested without a dataflow.

use std::collections::HashMap;

use serde_json::Value;

use crate::event::{Event, MotionRegion};

/// A region is explained by a track when their overlap is at least this
/// share of the smaller of the two: motion around a person is the union of
/// where they were and where they are, so it is often bigger than their box,
/// and a moving hand is smaller.
const EXPLAINED_OVERLAP: f64 = 0.2;
/// The same unexplained place is reported at most this often…
const REPEAT_S: f64 = 1.0;
/// …where "the same place" is within this many degrees each way.
const SAME_PLACE_DEG: f64 = 10.0;
/// A region this close to a side of the image touches that edge.
const EDGE: f64 = 0.02;

#[derive(Default)]
pub struct Attention {
    /// (node, track) → (label, box 0–1) of every live track.
    tracks: HashMap<(String, u64), (String, [f64; 4])>,
    /// When and where unexplained motion was last reported.
    recent: Vec<(f64, f64, f64)>,
}

impl Attention {
    pub fn new() -> Attention {
        Attention::default()
    }

    pub fn live_tracks(&self) -> usize {
        self.tracks.len()
    }

    /// Any event from the faces or objects node: tracks start, move, end.
    pub fn track_event(&mut self, e: &Value) {
        let (Some(node), Some(track)) = (e["node"].as_str(), e["track"].as_u64()) else {
            return;
        };
        let key = (node.to_string(), track);
        match e["type"].as_str() {
            // A hand's pose comes every frame its node looks, with its box:
            // fresher than `moved`, which waits for a 2° move.
            Some("appeared" | "moved" | "hand_pose") => {
                if let Some(b) = bbox(&e["box"]) {
                    let label = e["label"].as_str().unwrap_or("?").to_string();
                    self.tracks.insert(key, (label, b));
                }
            }
            Some("disappeared") => {
                self.tracks.remove(&key);
            }
            _ => {}
        }
    }

    /// A tracking node's `health`: forget its tracks that are not listed, in
    /// case their `disappeared` was lost or the node restarted.
    pub fn health(&mut self, e: &Value) {
        let (Some(node), Some(ids)) = (e["node"].as_str(), e["tracks"].as_array()) else {
            return;
        };
        let alive: Vec<u64> = ids.iter().filter_map(Value::as_u64).collect();
        self.tracks
            .retain(|(n, t), _| n != node || alive.contains(t));
    }

    /// A `motion` event at time `t` (seconds): the unexplained regions in it,
    /// as events, minus places already reported in the last second.
    pub fn motion(&mut self, t: f64, e: &Value) -> Vec<Event> {
        let Some(captured_ns) = e["captured_ns"].as_u64() else {
            return Vec::new();
        };
        self.recent.retain(|&(when, ..)| t - when < REPEAT_S);
        let mut out = Vec::new();
        for r in e["regions"].as_array().into_iter().flatten() {
            let Some(region) = parse_region(r) else {
                continue;
            };
            let explained = self
                .tracks
                .values()
                .any(|(_, b)| overlap_share(&region.bbox, b) >= EXPLAINED_OVERLAP);
            if explained {
                continue;
            }
            let repeat = self.recent.iter().any(|&(_, az, el)| {
                (az - region.azimuth).abs() < SAME_PLACE_DEG
                    && (el - region.elevation).abs() < SAME_PLACE_DEG
            });
            if repeat {
                continue;
            }
            self.recent.push((t, region.azimuth, region.elevation));
            out.push(Event::Unexplained {
                captured_ns,
                edge: edge(&region.bbox),
                region,
            });
        }
        out
    }
}

fn bbox(v: &Value) -> Option<[f64; 4]> {
    let a = v.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut b = [0.0; 4];
    for (i, x) in a.iter().enumerate() {
        b[i] = x.as_f64()?;
    }
    Some(b)
}

fn parse_region(v: &Value) -> Option<MotionRegion> {
    Some(MotionRegion {
        bbox: bbox(&v["box"])?,
        azimuth: v["azimuth"].as_f64()?,
        elevation: v["elevation"].as_f64()?,
        amount: v["amount"].as_f64().unwrap_or(0.0),
    })
}

/// Intersection over the smaller box's area.
fn overlap_share(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: &[f64; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let smaller = area(a).min(area(b));
    if smaller <= 0.0 {
        0.0
    } else {
        w * h / smaller
    }
}

/// Which edge of the view a box touches, sideways first: a robot turns
/// sideways far more readily than it looks up or down.
fn edge(b: &[f64; 4]) -> Option<&'static str> {
    if b[0] <= EDGE {
        Some("left")
    } else if b[2] >= 1.0 - EDGE {
        Some("right")
    } else if b[1] <= EDGE {
        Some("top")
    } else if b[3] >= 1.0 - EDGE {
        Some("bottom")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn motion_at(boxes: &[[f64; 4]]) -> Value {
        json!({"type": "motion", "captured_ns": 5, "regions": boxes.iter().map(|b| json!({
            "box": b, "azimuth": (0.5 - (b[0] + b[2]) / 2.0) * 100.0, "elevation": 0.0, "amount": 0.01
        })).collect::<Vec<_>>()})
    }

    fn appeared(node: &str, track: u64, b: [f64; 4]) -> Value {
        json!({"type": "appeared", "node": node, "track": track, "label": "person", "box": b})
    }

    #[test]
    fn motion_over_a_followed_person_is_explained() {
        let mut a = Attention::new();
        a.track_event(&appeared("objects", 1, [0.1, 0.2, 0.4, 1.0]));
        assert!(a
            .motion(0.0, &motion_at(&[[0.15, 0.3, 0.3, 0.6]]))
            .is_empty());
    }

    #[test]
    fn motion_over_nothing_known_is_unexplained_and_says_which_edge() {
        let mut a = Attention::new();
        a.track_event(&appeared("objects", 1, [0.1, 0.2, 0.4, 1.0]));
        let out = a.motion(
            0.0,
            &motion_at(&[[0.15, 0.3, 0.3, 0.6], [0.9, 0.4, 1.0, 0.6]]),
        );
        match &out[..] {
            [Event::Unexplained { edge, region, .. }] => {
                assert_eq!(*edge, Some("right"));
                assert_eq!(region.bbox, [0.9, 0.4, 1.0, 0.6]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_same_place_is_reported_once_a_second_not_every_frame() {
        let mut a = Attention::new();
        let m = motion_at(&[[0.6, 0.4, 0.7, 0.6]]);
        assert_eq!(a.motion(0.0, &m).len(), 1);
        assert!(a.motion(0.1, &m).is_empty());
        assert!(a.motion(0.9, &m).is_empty());
        assert_eq!(a.motion(1.1, &m).len(), 1);
    }

    #[test]
    fn a_track_that_disappeared_explains_nothing() {
        let mut a = Attention::new();
        a.track_event(&appeared("faces", 3, [0.4, 0.4, 0.5, 0.5]));
        a.track_event(&json!({"type": "disappeared", "node": "faces", "track": 3}));
        assert_eq!(a.live_tracks(), 0);
        assert_eq!(a.motion(0.0, &motion_at(&[[0.4, 0.4, 0.5, 0.5]])).len(), 1);
    }

    #[test]
    fn health_listing_drops_tracks_whose_disappeared_was_lost() {
        let mut a = Attention::new();
        a.track_event(&appeared("objects", 1, [0.0, 0.0, 0.1, 0.1]));
        a.track_event(&appeared("objects", 2, [0.5, 0.5, 0.6, 0.6]));
        a.track_event(&appeared("faces", 1, [0.2, 0.2, 0.3, 0.3]));
        a.health(&json!({"type": "health", "node": "objects", "tracks": [2]}));
        assert_eq!(a.live_tracks(), 2, "objects 1 forgotten; faces 1 untouched");
    }

    #[test]
    fn the_same_track_number_from_two_nodes_is_two_tracks() {
        let mut a = Attention::new();
        a.track_event(&appeared("faces", 1, [0.0, 0.0, 0.1, 0.1]));
        a.track_event(&appeared("objects", 1, [0.5, 0.5, 0.6, 0.6]));
        assert_eq!(a.live_tracks(), 2);
    }
}
