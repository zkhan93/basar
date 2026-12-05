//! The events Basar publishes, and their JSON (protocol/README.md §3).
//!
//! One encoding everywhere (AD-8): `type` names the event on the dataflow
//! and on ZeroMQ alike, and every event carries the same envelope, now with
//! the dora node that published it.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

#[derive(Debug)]
pub enum Event {
    Ready {
        resolution: [u16; 2],
    },
    /// Something changed in a frame (§3.2). `bbox` is `box` on the wire
    /// (`box` is a Rust keyword), 0–1 of the image.
    Motion {
        captured_ns: u64,
        bbox: [f64; 4],
        azimuth: f64,
        elevation: f64,
        amount: f64,
        /// The separate moving areas, largest first; the fields above are
        /// their union.
        regions: Vec<MotionRegion>,
    },
    /// Motion that overlaps nothing the faces or objects nodes are
    /// following: something moved that Basar cannot name (yet).
    Unexplained {
        captured_ns: u64,
        region: MotionRegion,
        /// "left" / "right" / "top" / "bottom" if the region touches that
        /// edge of the view: the thing may be mostly outside it.
        edge: Option<&'static str>,
    },
    /// A track became real, or is worth reporting again (§3.2).
    Appeared(Sighting),
    Moved(Sighting),
    Disappeared {
        track: u64,
        label: String,
        bbox: [f64; 4],
        azimuth: f64,
        elevation: f64,
        seen_s: f64,
    },
    /// A face's fingerprint (unit length).
    Fingerprint {
        captured_ns: u64,
        track: u64,
        model: String,
        vector: Vec<f32>,
        face_px: f64,
    },
    /// A followed hand's 21 points at one moment (PLAN.md phase B): what
    /// gestures are recognised from. Points are 0–1 of the image (x, y) and
    /// depth relative to the wrist (z, in units of the image width).
    HandPose {
        captured_ns: u64,
        track: u64,
        /// The person's hand: "left" or "right", and how sure.
        side: &'static str,
        side_score: f32,
        presence: f32,
        bbox: [f64; 4],
        azimuth: f64,
        elevation: f64,
        landmarks: Vec<[f64; 3]>,
    },
    /// The wake gesture was held: commands from this hand count for
    /// `armed_s` (PLAN.md phase C). Lets the robot acknowledge it.
    GestureArmed {
        captured_ns: u64,
        track: u64,
        side: String,
        wake: String,
        azimuth: f64,
        elevation: f64,
        armed_s: f64,
        /// The face the hand was linked to, and who that is, if enrolled.
        face: Option<u64>,
        person: Option<String>,
    },
    /// A registered command gesture, held by the hand that woke it.
    Gesture {
        captured_ns: u64,
        track: u64,
        side: String,
        name: String,
        /// "pose" or "swipe".
        kind: &'static str,
        /// A pose: how far from the nearest recorded example, in palm
        /// sizes (0 identical). `None` for a swipe.
        distance: Option<f64>,
        /// A swipe: how far the palm travelled, in palm sizes.
        travel: Option<f64>,
        held_s: f64,
        azimuth: f64,
        elevation: f64,
        face: Option<u64>,
        person: Option<String>,
    },
    /// The armed window closed without a command.
    GestureDisarmed {
        track: u64,
        reason: &'static str,
    },
    /// What is registered, sent at start and whenever it changes.
    /// The people node matched a face track's fingerprint to the people
    /// registered (`people/`): who it is, or `None` for someone not
    /// registered. Sent when a track's answer first comes, and when it changes.
    Identified {
        captured_ns: u64,
        track: u64,
        person: Option<String>,
        similarity: f64,
    },
    /// The people node read its folder: who is registered now.
    People {
        names: Vec<String>,
    },
    Gestures {
        wake: Option<String>,
        commands: Vec<String>,
    },
    Health(Health),
    Error {
        message: String,
    },
    Bye,
}

/// One moving area: box 0–1 of the image, its centre's bearing, how much
/// of the image it is.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionRegion {
    pub bbox: [f64; 4],
    pub azimuth: f64,
    pub elevation: f64,
    pub amount: f64,
}

/// A track at one moment: what `appeared` and `moved` carry. `bbox` is 0–1
/// of the image, like motion's.
#[derive(Debug, Clone, PartialEq)]
pub struct Sighting {
    pub captured_ns: u64,
    pub track: u64,
    pub label: String,
    pub confidence: f32,
    pub bbox: [f64; 4],
    pub azimuth: f64,
    pub elevation: f64,
    /// `moved` only: (azimuth, elevation) degrees a second. Positive azimuth
    /// is turning left, positive elevation is rising (AD-9).
    pub velocity: Option<(f64, f64)>,
}

/// The `health` event's body (§3.2); counters are since the node started.
#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    pub frames_received: u64,
    pub frames_skipped: u64,
    /// Frames a gated analyser actually looked at; `None` for analysers that
    /// look at every frame they get.
    pub frames_analysed: Option<u64>,
    /// Nodes that follow tracks: the ids alive now. A consumer drops any track
    /// of this node not listed — a lost `disappeared`, or a node restart,
    /// heals within one health period instead of never.
    pub tracks: Option<Vec<u64>>,
    /// Capture → event latency over the period: (p50, max) in ms, or `None`
    /// when no event about a frame was published in it.
    pub latency_ms: Option<(f64, f64)>,
}

/// Who is speaking: the envelope's `node` and `camera`.
#[derive(Debug, Clone)]
pub struct Source {
    pub node: String,
    pub camera: String,
}

impl Event {
    /// The JSON, envelope included (§3.1).
    pub fn encode(&self, from: &Source) -> String {
        let (kind, mut body) = match self {
            Event::Ready { resolution } => {
                ("ready", json!({"protocol": 2, "resolution": resolution}))
            }
            Event::Motion {
                captured_ns,
                bbox,
                azimuth,
                elevation,
                amount,
                regions,
            } => (
                "motion",
                json!({
                    "captured_ns": captured_ns,
                    "box": bbox.map(round4),
                    "azimuth": round1(*azimuth),
                    "elevation": round1(*elevation),
                    "amount": round4(*amount),
                    "regions": regions.iter().map(region).collect::<Vec<_>>(),
                }),
            ),
            Event::Unexplained {
                captured_ns,
                region: r,
                edge,
            } => {
                let mut body = region(r);
                body["captured_ns"] = json!(captured_ns);
                body["edge"] = json!(edge);
                ("unexplained_motion", body)
            }
            Event::Appeared(s) => ("appeared", sighting(s)),
            Event::Moved(s) => ("moved", sighting(s)),
            Event::Disappeared {
                track,
                label,
                bbox,
                azimuth,
                elevation,
                seen_s,
            } => (
                "disappeared",
                json!({
                    "track": track, "label": label, "box": bbox.map(round4),
                    "azimuth": round1(*azimuth), "elevation": round1(*elevation),
                    "seen_s": round1(*seen_s),
                }),
            ),
            Event::Fingerprint {
                captured_ns,
                track,
                model,
                vector,
                face_px,
            } => (
                "fingerprint",
                json!({
                    "captured_ns": captured_ns, "track": track, "model": model,
                    "vector": vector.iter().map(|v| round4(*v as f64)).collect::<Vec<_>>(),
                    "face_px": round1(*face_px),
                }),
            ),
            Event::HandPose {
                captured_ns,
                track,
                side,
                side_score,
                presence,
                bbox,
                azimuth,
                elevation,
                landmarks,
            } => (
                "hand_pose",
                json!({
                    "captured_ns": captured_ns, "track": track, "label": "hand",
                    "side": side, "side_score": round4(*side_score as f64),
                    "confidence": round4(*presence as f64), "box": bbox.map(round4),
                    "azimuth": round1(*azimuth), "elevation": round1(*elevation),
                    "landmarks": landmarks.iter().map(|p| p.map(round4)).collect::<Vec<_>>(),
                }),
            ),
            Event::GestureArmed {
                captured_ns,
                track,
                side,
                wake,
                azimuth,
                elevation,
                armed_s,
                face,
                person,
            } => (
                "gesture_armed",
                json!({
                    "captured_ns": captured_ns, "track": track, "side": side, "wake": wake,
                    "azimuth": round1(*azimuth), "elevation": round1(*elevation),
                    "armed_s": round1(*armed_s), "face": face, "person": person,
                }),
            ),
            Event::Gesture {
                captured_ns,
                track,
                side,
                name,
                kind,
                distance,
                travel,
                held_s,
                azimuth,
                elevation,
                face,
                person,
            } => (
                "gesture",
                json!({
                    "captured_ns": captured_ns, "track": track, "side": side, "name": name,
                    "kind": kind, "distance": distance.map(round4),
                    "travel": travel.map(round1), "held_s": round1(*held_s),
                    "azimuth": round1(*azimuth), "elevation": round1(*elevation),
                    "face": face, "person": person,
                }),
            ),
            Event::GestureDisarmed { track, reason } => (
                "gesture_disarmed",
                json!({ "track": track, "reason": reason }),
            ),
            Event::Identified {
                captured_ns,
                track,
                person,
                similarity,
            } => (
                "identified",
                json!({
                    "captured_ns": captured_ns, "track": track, "label": "face",
                    "person": person, "similarity": round4(*similarity),
                }),
            ),
            Event::People { names } => ("people", json!({ "names": names })),
            Event::Gestures { wake, commands } => {
                ("gestures", json!({ "wake": wake, "commands": commands }))
            }
            Event::Health(h) => {
                let mut body = json!({
                    "frames_received": h.frames_received,
                    "frames_skipped": h.frames_skipped,
                    "latency_ms": h.latency_ms.map(|(p50, max)| json!({
                        "p50": round1(p50), "max": round1(max)
                    })),
                });
                if let Some(n) = h.frames_analysed {
                    body["frames_analysed"] = json!(n);
                }
                if let Some(ids) = &h.tracks {
                    body["tracks"] = json!(ids);
                }
                ("health", body)
            }
            Event::Error { message } => ("error", json!({ "message": message })),
            Event::Bye => ("bye", json!({})),
        };
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let map = body.as_object_mut().expect("bodies are objects");
        map.insert("type".into(), Value::from(kind));
        map.insert("core".into(), Value::from("basar"));
        map.insert("node".into(), Value::from(from.node.as_str()));
        map.insert("camera".into(), Value::from(from.camera.as_str()));
        map.insert("ts".into(), Value::from((ts * 1000.0).round() / 1000.0));
        body.to_string()
    }
}

fn region(r: &MotionRegion) -> Value {
    json!({
        "box": r.bbox.map(round4), "azimuth": round1(r.azimuth),
        "elevation": round1(r.elevation), "amount": round4(r.amount),
    })
}

fn sighting(s: &Sighting) -> Value {
    let mut v = json!({
        "captured_ns": s.captured_ns, "track": s.track, "label": s.label,
        "confidence": round4(s.confidence as f64), "box": s.bbox.map(round4),
        "azimuth": round1(s.azimuth), "elevation": round1(s.elevation),
    });
    if let Some((az, el)) = s.velocity {
        v["velocity_dps"] = json!([round1(az), round1(el)]);
    }
    v
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from() -> Source {
        Source {
            node: "motion".into(),
            camera: "front".into(),
        }
    }

    #[test]
    fn every_event_has_the_envelope() {
        for e in [
            Event::Bye,
            Event::Ready {
                resolution: [640, 480],
            },
            Event::Error {
                message: "x".into(),
            },
        ] {
            let v: Value = serde_json::from_str(&e.encode(&from())).unwrap();
            for key in ["type", "core", "node", "camera", "ts"] {
                assert!(v.get(key).is_some(), "{key} missing from {v}");
            }
            assert_eq!(
                (v["core"].as_str(), v["node"].as_str()),
                (Some("basar"), Some("motion"))
            );
            assert_eq!(v["camera"], "front");
        }
    }

    #[test]
    fn motion_calls_bbox_box_on_the_wire_and_rounds() {
        let m = Event::Motion {
            captured_ns: 7,
            bbox: [0.1, 0.2, 0.333333, 0.4],
            azimuth: 12.345,
            elevation: -3.06,
            amount: 0.012345,
            regions: vec![],
        };
        let v: Value = serde_json::from_str(&m.encode(&from())).unwrap();
        assert_eq!(v["type"], "motion");
        assert_eq!(v["captured_ns"], 7);
        assert_eq!(v["box"][2], 0.3333);
        assert_eq!(
            (v["azimuth"].as_f64(), v["elevation"].as_f64()),
            (Some(12.3), Some(-3.1))
        );
        assert_eq!(v["amount"], 0.0123);
    }

    #[test]
    fn health_reports_no_latency_as_null() {
        let h = Event::Health(Health {
            frames_received: 3,
            frames_skipped: 1,
            frames_analysed: None,
            tracks: None,
            latency_ms: None,
        });
        let v: Value = serde_json::from_str(&h.encode(&from())).unwrap();
        assert_eq!(
            (v["type"].as_str(), v["frames_skipped"].as_u64()),
            (Some("health"), Some(1))
        );
        assert!(v["latency_ms"].is_null());
        assert!(v.get("frames_analysed").is_none());
    }

    #[test]
    fn a_sighting_carries_track_label_and_bearing() {
        let e = Event::Appeared(Sighting {
            captured_ns: 9,
            track: 3,
            label: "face".into(),
            confidence: 0.91234,
            bbox: [0.1, 0.2, 0.3, 0.4],
            azimuth: 12.34,
            elevation: -1.06,
            velocity: None,
        });
        let v: Value = serde_json::from_str(&e.encode(&from())).unwrap();
        assert_eq!(
            (v["type"].as_str(), v["track"].as_u64()),
            (Some("appeared"), Some(3))
        );
        assert_eq!(
            (v["label"].as_str(), v["confidence"].as_f64()),
            (Some("face"), Some(0.9123))
        );
        assert_eq!(v["azimuth"].as_f64(), Some(12.3));
    }
}
