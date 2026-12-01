//! `basar-objects` — the 80 COCO objects, people included, followed over time.
//!
//! ```text
//! inputs:  frame    (from the camera node, queue_size: 1)
//!          motion   (optional: motion/event, with --look-on-motion)
//! outputs: event    ready · appeared · moved · disappeared (label "person",
//!                   "cup", "tv" …) · health · error · bye
//! args:    --camera <camera.json> --onnxruntime <libonnxruntime.so or its dir>
//!          [--models ../models] [--threads 1] [--threshold 0.45] [--look-on-motion]
//!          [--max-fps 1]
//! ```
//!
//! NanoDet-Plus-m at 320×320: ~0.5 s a frame on one Pi 4 core, so it looks
//! a couple of times a second at most, and only when the gate says so. A
//! person here and a face from `basar-faces` are not duplicates — someone
//! seen from behind has no face; joining them is the robot core's job.

#[path = "analyser.rs"]
mod analyser;

use std::path::Path;
use std::process::ExitCode;

use analyser::Analyser;
use basar::frame::Frame;
use basar::models::{NanoDet, Runtime};
use basar::track::Detection;

const USAGE: &str = "basar-objects --camera <camera.json> --onnxruntime <path> [--models dir] \
[--threads 1] [--threshold 0.45] [--look-on-motion] [--max-fps n]";

struct Objects {
    _runtime: Runtime,
    detector: NanoDet,
}

impl Analyser for Objects {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String> {
        self.detector
            .detect(frame.pixels, frame.width as usize, frame.height as usize)
    }
}

fn main() -> ExitCode {
    analyser::run(
        analyser::parse("basar-objects", 0.45, 1.0),
        USAGE,
        |args, _camera| {
            let runtime = Runtime::load(&args.onnxruntime)?;
            let model = Path::new(&args.models).join("nanodet-plus-m-320.onnx");
            let detector = NanoDet::load(&runtime, &model, args.threads, args.threshold)?;
            Ok(Objects {
                _runtime: runtime,
                detector,
            })
        },
    )
}
