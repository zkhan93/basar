//! `basar-faces` — faces: where they are, followed over time, fingerprinted.
//!
//! ```text
//! inputs:  frame    (from the camera node, queue_size: 1)
//!          motion   (optional: motion/event, with --look-on-motion)
//! outputs: event    ready · appeared · moved · disappeared (label "face")
//!                   · fingerprint · health · error · bye
//!          crop     (with --crops) the 112×112 straightened face each
//!                   fingerprint was taken from, rgb8, with track and captured_ns
//! args:    --camera <camera.json> --onnxruntime <libonnxruntime.so or its dir>
//!          [--models ../models] [--threads 1] [--threshold 0.6] [--look-on-motion]
//!          [--max-fps 3] [--detect-scale 1.0] [--fingerprint-every 5] [--crops]
//!
//! `--detect-scale 0.5` detects on a half-size copy (4× cheaper; faces under
//! ~20 px at full size are missed) and fingerprints from the full frame.
//! ```
//!
//! YuNet finds faces and their landmarks; the tracker follows them; SFace
//! fingerprints a face when its track appears and every 5 s after
//! (`--fingerprint-every`) — never every frame, because one fingerprint
//! costs ~0.6 s on a Pi 4. On the server it is milliseconds, and the
//! people node names faces from these, so robot.yml asks for one a second:
//! a face is named a second after a head turns, not five. Detection and
//! fingerprinting are one node on purpose: the fingerprint needs the frame
//! and the landmarks the detector just produced, and a second process would
//! only add memory and a hand-off (docs/DECISIONS.md AD-13).

#[path = "analyser.rs"]
mod analyser;

use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use analyser::{Analyser, Image, Tracked};
use basar::event::Event;
use basar::frame::Frame;
use basar::imgops;
use basar::models::{Face, Runtime, SFace, YuNet};
use basar::track::Detection;

const USAGE: &str = "basar-faces --camera <camera.json> --onnxruntime <path> [--models dir] \
[--threads 1] [--threshold 0.6] [--look-on-motion] [--max-fps n] [--fingerprint-every s] [--crops]";

struct Faces {
    _runtime: Runtime,
    detector: YuNet,
    embedder: SFace,
    /// This frame's faces, in the order of the detections returned.
    seen: Vec<Face>,
    /// `--detect-scale`: detect on a copy this much smaller.
    scale: f64,
    last_fingerprint: HashMap<u64, Instant>,
    refingerprint: Duration,
    /// `--crops`: the faces fingerprinted this frame, for the `crop` output.
    /// The very image the fingerprint saw, so a person's enrolled samples
    /// can be looked at — and a bad one (a blink, someone else) removed
    /// (the user, 2026-12-05; protocol §3.5 had planned crops).
    crops: Option<Vec<Image>>,
}

impl Analyser for Faces {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String> {
        let (w, h) = (frame.width as usize, frame.height as usize);
        self.seen = if self.scale < 1.0 {
            // Detect on a smaller copy — YuNet at 320×192 is ~4× cheaper than
            // at 640×384 on a Pi 4 (66 vs 251 ms) — then put boxes and
            // landmarks back in full-frame pixels, so the fingerprint is taken
            // from the full-resolution face.
            let (sw, sh) = (
                ((w as f64 * self.scale).round() as usize).max(32),
                ((h as f64 * self.scale).round() as usize).max(32),
            );
            let small = imgops::resize(frame.pixels, w, h, sw, sh);
            let (kx, ky) = (w as f64 / sw as f64, h as f64 / sh as f64);
            let mut faces = self.detector.detect(&small, sw, sh)?;
            for f in &mut faces {
                f.bbox = [
                    f.bbox[0] * kx,
                    f.bbox[1] * ky,
                    f.bbox[2] * kx,
                    f.bbox[3] * ky,
                ];
                for p in &mut f.landmarks {
                    *p = (p.0 * kx, p.1 * ky);
                }
            }
            faces
        } else {
            self.detector.detect(frame.pixels, w, h)?
        };
        Ok(self
            .seen
            .iter()
            .map(|f| Detection {
                follows: None,
                bbox: f.bbox,
                score: f.score,
                label: "face".into(),
            })
            .collect())
    }

    fn after(&mut self, frame: &Frame, tracked: &Tracked) -> Vec<Event> {
        let (tracks, appeared) = (tracked.tracks, tracked.appeared);
        let (w, h) = (frame.width as usize, frame.height as usize);
        let now = Instant::now();
        let mut out = Vec::new();
        for (face, &track) in self.seen.iter().zip(tracks) {
            // Due when it appeared, when it is time again — or when there is
            // no record of it: forgetting a face missed for one frame used to
            // leave it never fingerprinted again (`is_some_and` on a missing
            // entry), so a face that stayed in view stayed unnamed (2026-12-05).
            let due = appeared.contains(&track)
                || self
                    .last_fingerprint
                    .get(&track)
                    .is_none_or(|t| now.duration_since(*t) >= self.refingerprint);
            if !due {
                continue;
            }
            match self.embedder.embed(frame.pixels, w, h, face) {
                Ok(vector) => {
                    self.last_fingerprint.insert(track, now);
                    if let Some(crops) = &mut self.crops {
                        crops.push(Image {
                            output: "crop",
                            track,
                            captured_ns: frame.captured_ns,
                            width: 112,
                            height: 112,
                            rgb: SFace::align(frame.pixels, w, h, face),
                        });
                    }
                    out.push(Event::Fingerprint {
                        captured_ns: frame.captured_ns,
                        track,
                        model: SFace::NAME.into(),
                        vector,
                        face_px: face.bbox[2] - face.bbox[0],
                    });
                }
                Err(e) => eprintln!("basar-faces: fingerprint failed: {e}"),
            }
        }
        // Forget tracks that no longer exist, so the map does not grow — by
        // the tracker's count, not this frame's detections: a face missed
        // for a frame still exists.
        self.last_fingerprint
            .retain(|t, _| tracked.live.contains(t) || tracks.contains(t));
        out
    }

    fn images(&mut self) -> Vec<Image> {
        self.crops.as_mut().map(std::mem::take).unwrap_or_default()
    }
}

fn main() -> ExitCode {
    analyser::run(
        analyser::parse("basar-faces", 0.6, 3.0),
        USAGE,
        |args, _camera| {
            let runtime = Runtime::load(&args.onnxruntime)?;
            let models = Path::new(&args.models);
            let detector = YuNet::load(
                &runtime,
                &models.join("yunet-2023mar-dynamic.onnx"),
                args.threads,
                args.threshold,
            )?;
            let embedder = SFace::load(&runtime, &models.join("sface-2021dec.onnx"), args.threads)?;
            Ok(Faces {
                _runtime: runtime,
                detector,
                embedder,
                seen: Vec::new(),
                scale: args.detect_scale,
                last_fingerprint: HashMap::new(),
                refingerprint: Duration::from_secs_f64(args.fingerprint_every),
                crops: args.crops.then(Vec::new),
            })
        },
    )
}
