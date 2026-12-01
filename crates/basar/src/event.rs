//! The events Basar publishes, and their JSON (protocol/README.md §3).
//!
//! One encoding everywhere (AD-8): `type` names the event on the dataflow
//! and on ZeroMQ alike, and every event carries the same envelope, now with
//! the dora node that published it.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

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
    },
    Health(Health),
    Error {
        message: String,
    },
    Bye,
}

/// The `health` event's body (§3.2); counters are since the node started.
#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    pub frames_received: u64,
    pub frames_skipped: u64,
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
            } => (
                "motion",
                json!({
                    "captured_ns": captured_ns,
                    "box": bbox.map(round4),
                    "azimuth": round1(*azimuth),
                    "elevation": round1(*elevation),
                    "amount": round4(*amount),
                }),
            ),
            Event::Health(h) => (
                "health",
                json!({
                    "frames_received": h.frames_received,
                    "frames_skipped": h.frames_skipped,
                    "latency_ms": h.latency_ms.map(|(p50, max)| json!({
                        "p50": round1(p50), "max": round1(max)
                    })),
                }),
            ),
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
            latency_ms: None,
        });
        let v: Value = serde_json::from_str(&h.encode(&from())).unwrap();
        assert_eq!(
            (v["type"].as_str(), v["frames_skipped"].as_u64()),
            (Some("health"), Some(1))
        );
        assert!(v["latency_ms"].is_null());
    }
}
