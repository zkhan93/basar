//! The motion analyser: "something changed over there" (protocol/README.md
//! §4.2, build order step 3).
//!
//! No model. Each analysed frame is compared with the *previous analysed*
//! frame, on a coarse grid; the changed samples' bounding box becomes a
//! `motion` event with the bearing of its centre. It is cheap enough to run
//! on every frame on a Pi, and it is the first end-to-end proof of the
//! geometry: pixels in, a direction in the robot's frame out.
//!
//! It is a frame-bus reader like any other analyser will be: it takes the
//! newest frame when it is free and skips the rest (AD-4). So "previous" is
//! the previous frame *it saw*, which may be several frames back when it is
//! slow — a bigger box, never a stale one.
//!
//! The pieces are kept apart so the detection is testable without threads:
//! [`Grid::sample`] and [`Grid::compare`] are pure; [`run`] is the loop.

use std::sync::Arc;
use std::time::Duration;

use crate::bus::event_bus::EventBus;
use crate::bus::frame_bus::{Cursor, Next};
use crate::camera::Camera;
use crate::frame::Frame;
use crate::health::Stats;
use crate::protocol::Event;

/// The name in `ready.analysers` and `health.frames_analysed`.
pub const NAME: &str = "motion";

/// Every 8th pixel each way: 80×60 = 4,800 samples at 640×480. Finer finds
/// smaller things and costs more; at 8 a person across the room is still
/// several samples wide.
const STEP: usize = 8;
/// A sample has changed when any one channel moved by more than this.
/// Per channel, not brightness: a red thing on a grey wall can have the same
/// R+G+B (the `crossing` scene is built that way on purpose), and a
/// brightness-only detector is blind to it. 40/255 is above sensor noise and
/// slow light changes, below any real object passing.
const THRESHOLD: u8 = 40;
/// Fewer changed samples than this is noise (a flicker, a compression
/// artefact), not motion.
const MIN_CHANGED: usize = 3;
/// How long to wait for a frame before looking again; only bounds how late
/// the thread notices the bus closing.
const POLL: Duration = Duration::from_millis(200);

/// Where the samples are, for one resolution.
pub struct Grid {
    width: usize,
    height: usize,
    cols: usize,
    rows: usize,
}

/// One frame's samples: RGB per grid point, row by row.
pub type Samples = Vec<[u8; 3]>;

/// What changed between two frames, in pixels (continuous, §5.1).
#[derive(Debug, PartialEq)]
pub struct Change {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Changed samples / all samples, 0–1.
    pub amount: f64,
}

impl Grid {
    pub fn new(width: u16, height: u16) -> Grid {
        let (width, height) = (width as usize, height as usize);
        // Samples sit in the middle of each STEP×STEP cell, so a cell's
        // sample stands for the whole cell and the box can be the cells'.
        // A last partial cell gets a sample only if its middle is in the image.
        let count = |n: usize| (n + STEP / 2 - 1) / STEP;
        Grid {
            width,
            height,
            cols: count(width),
            rows: count(height),
        }
    }

    pub fn sample(&self, frame: &Frame) -> Samples {
        // frame::read already refused any other size; this guards the grid
        // against being reused for a different camera.
        assert_eq!(
            (frame.width as usize, frame.height as usize),
            (self.width, self.height),
            "a frame of another size than the grid"
        );
        let mut out = Vec::with_capacity(self.cols * self.rows);
        for r in 0..self.rows {
            let row = (r * STEP + STEP / 2) * frame.stride;
            for c in 0..self.cols {
                let i = row + (c * STEP + STEP / 2) * 3;
                out.push([frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]]);
            }
        }
        out
    }

    /// The box around every changed sample, or `None` if too few changed.
    pub fn compare(&self, before: &Samples, after: &Samples) -> Option<Change> {
        let (mut c0, mut r0, mut c1, mut r1) = (usize::MAX, usize::MAX, 0, 0);
        let mut changed = 0;
        for (i, (a, b)) in before.iter().zip(after).enumerate() {
            if (0..3).any(|k| a[k].abs_diff(b[k]) > THRESHOLD) {
                let (r, c) = (i / self.cols, i % self.cols);
                (c0, r0, c1, r1) = (c0.min(c), r0.min(r), c1.max(c), r1.max(r));
                changed += 1;
            }
        }
        if changed < MIN_CHANGED {
            return None;
        }
        Some(Change {
            x0: (c0 * STEP) as f64,
            y0: (r0 * STEP) as f64,
            x1: ((c1 + 1) * STEP).min(self.width) as f64,
            y1: ((r1 + 1) * STEP).min(self.height) as f64,
            amount: changed as f64 / after.len() as f64,
        })
    }
}

/// The `motion` event for a change seen in a frame captured at `captured_ns`.
pub fn event(camera: &Camera, captured_ns: u64, c: &Change) -> Event {
    let (w, h) = (camera.width as f64, camera.height as f64);
    let (azimuth, elevation) = camera.bearing((c.x0 + c.x1) / 2.0, (c.y0 + c.y1) / 2.0);
    Event::Motion {
        captured_ns,
        bbox: [c.x0 / w, c.y0 / h, c.x1 / w, c.y1 / h],
        azimuth,
        elevation,
        amount: c.amount,
    }
}

/// The analyser thread: until the frame bus closes, take the newest frame,
/// compare, publish. Returns when the bus is closed (end of session).
pub fn run(mut frames: Cursor, camera: &Camera, events: &EventBus, stats: &Arc<Stats>) {
    let grid = Grid::new(camera.width, camera.height);
    let mut before: Option<Samples> = None;
    loop {
        let frame = match frames.next(POLL) {
            Next::Frame(frame, _skipped) => frame,
            Next::Timeout => continue,
            Next::Closed => return,
        };
        let after = grid.sample(&frame);
        stats.analysed(NAME);
        if let Some(change) = before.as_ref().and_then(|b| grid.compare(b, &after)) {
            events.publish(event(camera, frame.captured_ns, &change));
            stats.latency(frame.captured_ns);
        }
        before = Some(after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u16 = 640;
    const H: u16 = 480;
    const GREY: [u8; 3] = [100, 100, 100];
    /// Same R+G+B as GREY: invisible to a brightness detector.
    const RED: [u8; 3] = [200, 50, 50];

    /// A grey frame with an optional coloured square at (x, y), side `s`.
    fn frame(square: Option<(usize, usize, usize)>) -> Frame {
        let (w, h) = (W as usize, H as usize);
        let mut pixels = GREY.repeat(w * h);
        if let Some((x, y, s)) = square {
            for row in y..y + s {
                for col in x..x + s {
                    let i = (row * w + col) * 3;
                    pixels[i..i + 3].copy_from_slice(&RED);
                }
            }
        }
        Frame {
            seq: 0,
            captured_ns: 0,
            width: W,
            height: H,
            stride: w * 3,
            pixels,
        }
    }

    fn change(a: &Frame, b: &Frame) -> Option<Change> {
        let g = Grid::new(W, H);
        g.compare(&g.sample(a), &g.sample(b))
    }

    #[test]
    fn the_grid_is_80_by_60_at_640x480() {
        let g = Grid::new(W, H);
        assert_eq!((g.cols, g.rows), (80, 60));
        assert_eq!(g.sample(&frame(None)).len(), 4800);
    }

    #[test]
    fn nothing_changed_is_no_motion() {
        assert_eq!(change(&frame(None), &frame(None)), None);
    }

    #[test]
    fn a_colour_change_of_equal_brightness_is_seen() {
        let c = change(&frame(None), &frame(Some((320, 240, 64)))).expect("motion");
        // 64 px from a cell edge covers exactly 8 cells each way.
        assert_eq!((c.x0, c.y0, c.x1, c.y1), (320.0, 240.0, 384.0, 304.0));
        assert!((c.amount - 64.0 / 4800.0).abs() < 1e-9);
    }

    #[test]
    fn a_speck_smaller_than_min_changed_is_noise() {
        // 8×8 at a cell's sample point: exactly one sample changes.
        assert_eq!(change(&frame(None), &frame(Some((0, 0, 8)))), None);
    }

    #[test]
    fn a_move_boxes_where_it_was_and_where_it_is() {
        let c = change(&frame(Some((64, 64, 32))), &frame(Some((160, 64, 32)))).unwrap();
        assert_eq!((c.x0, c.x1), (64.0, 192.0));
    }

    #[test]
    fn the_event_carries_the_bearing_of_the_box_centre() {
        let camera = Camera::from_json(
            r#"{"id":"t","resolution":[640,480],
                "intrinsics":{"fx":600,"fy":600,"cx":320,"cy":240}}"#,
        )
        .unwrap();
        // A box centred 100 px left of centre: atan(100/600) = 9.46° left.
        let c = Change {
            x0: 200.0,
            y0: 220.0,
            x1: 240.0,
            y1: 260.0,
            amount: 0.01,
        };
        match event(&camera, 42, &c) {
            Event::Motion {
                captured_ns,
                azimuth,
                elevation,
                bbox,
                ..
            } => {
                assert_eq!(captured_ns, 42);
                assert!((azimuth - 9.46).abs() < 0.01, "{azimuth}");
                assert!(elevation.abs() < 1e-9);
                assert_eq!(bbox[0], 200.0 / 640.0);
            }
            _ => panic!("not a motion event"),
        }
    }
}
