//! `basar-hands` — hands: found, followed, and their 21 points every frame.
//!
//! ```text
//! inputs:  frame    (rgb8, queue_size: 1)
//!          motion   (optional: motion/event, with --look-on-motion)
//! outputs: event    ready · appeared · moved · disappeared (label "hand")
//!                   · hand_pose · health · error · bye
//! args:    --camera <camera.json> --onnxruntime <libonnxruntime.so or its dir>
//!          [--models ../models] [--threads 1] [--threshold 0.6]
//!          [--look-on-motion] [--look-while-tracking] [--max-fps 15]
//! ```
//!
//! MediaPipe's hand pipeline (`hands.rs`): the palm detector finds a hand,
//! the landmark model finds its 21 points, and from then on each frame's
//! points say where to look in the next — the palm detector runs only when
//! no hand is followed, or once a second to find a second one. A hand is
//! one track (`appeared` … `disappeared`, like faces and objects), and every
//! frame it is analysed in, a `hand_pose` carries its points: gestures are
//! recognised from those, downstream of this node (PLAN.md phase C).
//!
//! `--look-while-tracking` keeps it looking at every frame while a hand is
//! followed, up to `--max-fps`: a gesture is a few hundred milliseconds,
//! and a hand held still in a pose makes no motion to open the gate.

#[path = "analyser.rs"]
mod analyser;

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use analyser::{Analyser, Tracked};
use basar::camera::Camera;
use basar::event::Event;
use basar::frame::Frame;
use basar::hands::{Hand, HandLandmarker, PalmDetector, Roi};
use basar::models::Runtime;
use basar::report;
use basar::track::{iou, Detection};

const USAGE: &str = "basar-hands --camera <camera.json> --onnxruntime <path> [--models dir] \
[--threads 1] [--threshold 0.6] [--look-on-motion] [--look-while-tracking] [--max-fps n]";

/// A followed hand is kept while the landmark model is at least this sure
/// it is a hand (MediaPipe's tracking threshold).
const KEEP: f32 = 0.5;
/// A palm becomes a hand only if the landmark model agrees this strongly
/// (the OpenCV zoo's threshold): a palm detector false positive rarely
/// survives a second model.
const ACCEPT: f32 = 0.8;
/// While fewer than two hands are followed, look for another this often.
const SEARCH_EVERY: Duration = Duration::from_secs(1);
const MAX_HANDS: usize = 2;
/// A followed hand the landmark model lost is still claimed for this long:
/// a hand found again by the palm detector in that time, near where it was,
/// is that hand, not a new one. A fast swipe blurs the hand out of its
/// region for a frame or two; as a new track it disarmed the gesture it was
/// making ("hand lost", twice in the first swipe test). The tracker's
/// overlap could not join them — the hand had moved a box-width or more —
/// and the tracker keeps a missed track alive for 1.5 s, so this is shorter.
const RECLAIM: Duration = Duration::from_millis(1000);

struct Hands {
    _runtime: Runtime,
    palms: PalmDetector,
    landmarks: HandLandmarker,
    camera: Camera,
    /// Where each followed hand should be in the next frame, and its track:
    /// the hand found there is that track (`Detection::follows`), however
    /// far it moved — a quick hand otherwise overlapped its last box too
    /// little and became a new track (ids 56 → 61 in six seconds, measured).
    regions: Vec<(Roi, u64)>,
    /// This frame's hands, in the order of the detections returned, with
    /// the track each was looked for as.
    seen: Vec<(Hand, Option<u64>)>,
    /// Followed hands the landmark model lost: where they were, their
    /// track, and when ([`RECLAIM`]).
    missing: Vec<(Roi, u64, Instant)>,
    last_search: Option<Instant>,
}

impl Analyser for Hands {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String> {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let mut hands: Vec<(Hand, Option<u64>)> = Vec::new();
        let now = Instant::now();
        for (roi, track) in std::mem::take(&mut self.regions) {
            let hand = self.landmarks.estimate(frame.pixels, w, h, &roi)?;
            if hand.presence >= KEEP {
                hands.push((hand, Some(track)));
            } else {
                self.missing.push((roi, track, now));
            }
        }
        self.missing.retain(|(_, track, when)| {
            now.duration_since(*when) < RECLAIM && !hands.iter().any(|h| h.1 == Some(*track))
        });
        let due = hands.is_empty()
            || self
                .last_search
                .is_none_or(|t| now.duration_since(t) >= SEARCH_EVERY);
        if hands.len() < MAX_HANDS && due {
            self.last_search = Some(now);
            for palm in self.palms.detect(frame.pixels, w, h)? {
                // A palm inside a hand already followed is that hand.
                let (px, py) = (
                    (palm.bbox[0] + palm.bbox[2]) / 2.0,
                    (palm.bbox[1] + palm.bbox[3]) / 2.0,
                );
                let known = hands.iter().any(|(hd, _)| {
                    let b = hd.bbox();
                    px >= b[0] && px <= b[2] && py >= b[1] && py <= b[3]
                });
                if known || hands.len() >= MAX_HANDS {
                    continue;
                }
                let hand = self
                    .landmarks
                    .estimate(frame.pixels, w, h, &Roi::from_palm(&palm))?;
                if hand.presence >= ACCEPT {
                    let follows = self.reclaim(&hand, w as f64);
                    hands.push((hand, follows));
                }
            }
        }
        // Two regions that drifted onto one hand: keep the surer.
        hands.sort_by(|a, b| b.0.presence.total_cmp(&a.0.presence));
        let mut kept: Vec<(Hand, Option<u64>)> = Vec::new();
        for hd in hands {
            if kept.iter().all(|k| iou(&k.0.bbox(), &hd.0.bbox()) < 0.5) {
                kept.push(hd);
            }
        }
        self.seen = kept;
        Ok(self
            .seen
            .iter()
            .map(|(hd, track)| Detection {
                bbox: hd.bbox(),
                score: hd.presence,
                label: "hand".into(),
                follows: *track,
            })
            .collect())
    }

    fn after(&mut self, frame: &Frame, tracked: &Tracked) -> Vec<Event> {
        // A lost hand's track that the tracker has given up on is not
        // reclaimable.
        self.missing
            .retain(|(_, track, _)| tracked.live.contains(track));
        let (w, h) = (frame.width as f64, frame.height as f64);
        // Next frame looks for each hand where its points put it, as the
        // track the tracker just gave it.
        self.regions = self
            .seen
            .iter()
            .zip(tracked.tracks)
            .map(|((hand, _), &track)| (Roi::from_landmarks(&hand.landmarks), track))
            .collect();
        self.seen
            .iter()
            .map(|(hand, _)| hand)
            .zip(tracked.tracks)
            .filter(|(_, track)| tracked.live.contains(track))
            .map(|(hand, &track)| {
                let (bbox, azimuth, elevation) = report::place(&self.camera, &hand.bbox());
                let (side, side_score) = hand.side();
                Event::HandPose {
                    captured_ns: frame.captured_ns,
                    track,
                    side,
                    side_score,
                    presence: hand.presence,
                    bbox,
                    azimuth,
                    elevation,
                    landmarks: hand
                        .landmarks
                        .iter()
                        .map(|p| [p[0] / w, p[1] / h, p[2] / w])
                        .collect(),
                }
            })
            .collect()
    }
}

impl Hands {
    /// The lost hand (if any) a newly found `hand` is: the nearest within
    /// half the frame's width — a swipe crosses a fair part of the frame,
    /// but a hand across the room is someone else's.
    fn reclaim(&mut self, hand: &Hand, width: f64) -> Option<u64> {
        let b = hand.bbox();
        let (x, y) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        let (i, d) = self
            .missing
            .iter()
            .enumerate()
            .map(|(i, (roi, ..))| (i, (roi.cx - x).hypot(roi.cy - y)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        if d > width / 2.0 {
            return None;
        }
        Some(self.missing.remove(i).1)
    }
}

fn main() -> ExitCode {
    analyser::run(
        analyser::parse("basar-hands", 0.6, 15.0),
        USAGE,
        |args, camera| {
            let runtime = Runtime::load(&args.onnxruntime)?;
            let models = Path::new(&args.models);
            let palms = PalmDetector::load(
                &runtime,
                &models.join("palm-detection-mediapipe-2023feb.onnx"),
                args.threads,
                args.threshold,
            )?;
            let landmarks = HandLandmarker::load(
                &runtime,
                &models.join("handpose-estimation-mediapipe-2023feb.onnx"),
                args.threads,
            )?;
            Ok(Hands {
                _runtime: runtime,
                palms,
                landmarks,
                camera: camera.clone(),
                regions: Vec::new(),
                seen: Vec::new(),
                missing: Vec::new(),
                last_search: None,
            })
        },
    )
}
