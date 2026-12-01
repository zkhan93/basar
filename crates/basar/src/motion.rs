//! The motion analyser: "something changed over there" (protocol/README.md
//! §3.2, build order step 3). The `basar-motion` node is this plus a loop.
//!
//! No model. Each analysed frame is compared with the *previous analysed*
//! frame, on a coarse grid; the changed samples' bounding box becomes a
//! `motion` event with the bearing of its centre. It is cheap enough to run
//! on every frame on a Pi, and it is the first end-to-end proof of the
//! geometry: pixels in, a direction in the robot's frame out.
//!
//! Its frame input is `queue_size: 1` like every analyser's: it gets the
//! newest frame when it is free and dora drops the rest (AD-4). So
//! "previous" is the previous frame *it saw*, which may be several frames
//! back when it is slow — a bigger box, never a stale one.
//!
//! Pure, so the detection is tested without a dataflow: [`Grid::sample`] and
//! [`Grid::compare`] do the work, [`Motion`] remembers the previous frame.

use crate::camera::Camera;
use crate::event::Event;
use crate::frame::Frame;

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
    /// The separate moving areas inside the box above, largest first — two
    /// people moving apart are two regions, not one box between them. Each
    /// has the same five fields; the box above is their union.
    pub regions: Vec<Region>,
}

/// One connected moving area, in pixels.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Region {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub amount: f64,
}

/// At most this many regions per frame; the rest are the smallest.
const MAX_REGIONS: usize = 8;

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
            let row = (r * STEP + STEP / 2) * self.width * 3;
            for c in 0..self.cols {
                let i = row + (c * STEP + STEP / 2) * 3;
                out.push([frame.pixels[i], frame.pixels[i + 1], frame.pixels[i + 2]]);
            }
        }
        out
    }

    /// The box around every changed sample, or `None` if too few changed.
    /// The moving regions, and their union, or `None` if nothing moved.
    ///
    /// Changed samples are grouped into regions by touching (8 neighbours),
    /// after growing each by one cell so that one moving thing whose middle
    /// matches the background (a plain shirt) is still one region. A region
    /// of fewer than `MIN_CHANGED` samples is noise.
    pub fn compare(&self, before: &Samples, after: &Samples) -> Option<Change> {
        let (cols, rows) = (self.cols, self.rows);
        let changed: Vec<bool> = before
            .iter()
            .zip(after)
            .map(|(a, b)| (0..3).any(|k| a[k].abs_diff(b[k]) > THRESHOLD))
            .collect();
        let near = |i: usize| {
            let (r, c) = ((i / cols) as isize, (i % cols) as isize);
            (-1..=1).flat_map(move |dr| (-1..=1).map(move |dc| (r + dr, c + dc)))
        };
        let inside =
            |r: isize, c: isize| r >= 0 && c >= 0 && (r as usize) < rows && (c as usize) < cols;
        // Grow by one cell, then label the grown mask's connected parts.
        let grown: Vec<bool> = (0..changed.len())
            .map(|i| near(i).any(|(r, c)| inside(r, c) && changed[r as usize * cols + c as usize]))
            .collect();
        let mut label = vec![usize::MAX; changed.len()];
        let mut regions = Vec::new();
        for start in 0..changed.len() {
            if !grown[start] || label[start] != usize::MAX {
                continue;
            }
            let id = regions.len();
            let (mut c0, mut r0, mut c1, mut r1, mut n) = (usize::MAX, usize::MAX, 0, 0, 0);
            let mut stack = vec![start];
            label[start] = id;
            while let Some(i) = stack.pop() {
                if changed[i] {
                    let (r, c) = (i / cols, i % cols);
                    (c0, r0, c1, r1) = (c0.min(c), r0.min(r), c1.max(c), r1.max(r));
                    n += 1;
                }
                for (r, c) in near(i) {
                    if inside(r, c) {
                        let j = r as usize * cols + c as usize;
                        if grown[j] && label[j] == usize::MAX {
                            label[j] = id;
                            stack.push(j);
                        }
                    }
                }
            }
            regions.push((n, c0, r0, c1, r1));
        }
        let total = after.len() as f64;
        let mut kept: Vec<Region> = regions
            .into_iter()
            .filter(|&(n, ..)| n >= MIN_CHANGED)
            .map(|(n, c0, r0, c1, r1)| Region {
                x0: (c0 * STEP) as f64,
                y0: (r0 * STEP) as f64,
                x1: ((c1 + 1) * STEP).min(self.width) as f64,
                y1: ((r1 + 1) * STEP).min(self.height) as f64,
                amount: n as f64 / total,
            })
            .collect();
        if kept.is_empty() {
            return None;
        }
        kept.sort_by(|a, b| b.amount.total_cmp(&a.amount));
        kept.truncate(MAX_REGIONS);
        let fold = |f: fn(f64, f64) -> f64, g: fn(&Region) -> f64| {
            kept.iter().map(g).reduce(f).expect("not empty")
        };
        Some(Change {
            x0: fold(f64::min, |r| r.x0),
            y0: fold(f64::min, |r| r.y0),
            x1: fold(f64::max, |r| r.x1),
            y1: fold(f64::max, |r| r.y1),
            amount: kept.iter().map(|r| r.amount).sum(),
            regions: kept,
        })
    }
}

/// The `motion` event for a change seen in a frame captured at `captured_ns`.
pub fn event(camera: &Camera, captured_ns: u64, c: &Change) -> Event {
    let (w, h) = (camera.width as f64, camera.height as f64);
    let place = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let (azimuth, elevation) = camera.bearing((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        ([x0 / w, y0 / h, x1 / w, y1 / h], azimuth, elevation)
    };
    let (bbox, azimuth, elevation) = place(c.x0, c.y0, c.x1, c.y1);
    Event::Motion {
        captured_ns,
        bbox,
        azimuth,
        elevation,
        amount: c.amount,
        regions: c
            .regions
            .iter()
            .map(|r| {
                let (bbox, azimuth, elevation) = place(r.x0, r.y0, r.x1, r.y1);
                crate::event::MotionRegion {
                    bbox,
                    azimuth,
                    elevation,
                    amount: r.amount,
                }
            })
            .collect(),
    }
}

/// The analyser's state between frames: the grid, and the last frame seen.
pub struct Motion {
    grid: Grid,
    before: Option<Samples>,
}

impl Motion {
    pub fn new(camera: &Camera) -> Motion {
        Motion {
            grid: Grid::new(camera.width, camera.height),
            before: None,
        }
    }

    /// What changed since the previous frame this analyser saw. The first
    /// frame only sets the baseline.
    pub fn next(&mut self, frame: &Frame) -> Option<Change> {
        let after = self.grid.sample(frame);
        let change = self
            .before
            .as_ref()
            .and_then(|b| self.grid.compare(b, &after));
        self.before = Some(after);
        change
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

    /// A grey image with an optional coloured square at (x, y), side `s`.
    fn image(square: Option<(usize, usize, usize)>) -> Vec<u8> {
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
        pixels
    }

    fn frame(pixels: &[u8]) -> Frame<'_> {
        Frame {
            seq: 0,
            captured_ns: 0,
            width: W,
            height: H,
            pixels,
        }
    }

    fn change(
        a: Option<(usize, usize, usize)>,
        b: Option<(usize, usize, usize)>,
    ) -> Option<Change> {
        let (a, b) = (image(a), image(b));
        let g = Grid::new(W, H);
        g.compare(&g.sample(&frame(&a)), &g.sample(&frame(&b)))
    }

    #[test]
    fn the_grid_is_80_by_60_at_640x480() {
        let g = Grid::new(W, H);
        assert_eq!((g.cols, g.rows), (80, 60));
        assert_eq!(g.sample(&frame(&image(None))).len(), 4800);
    }

    #[test]
    fn nothing_changed_is_no_motion() {
        assert_eq!(change(None, None), None);
    }

    #[test]
    fn a_colour_change_of_equal_brightness_is_seen() {
        let c = change(None, Some((320, 240, 64))).expect("motion");
        // 64 px from a cell edge covers exactly 8 cells each way.
        assert_eq!((c.x0, c.y0, c.x1, c.y1), (320.0, 240.0, 384.0, 304.0));
        assert!((c.amount - 64.0 / 4800.0).abs() < 1e-9);
    }

    #[test]
    fn a_speck_smaller_than_min_changed_is_noise() {
        // 8×8 at a cell's sample point: exactly one sample changes.
        assert_eq!(change(None, Some((0, 0, 8))), None);
    }

    #[test]
    fn a_move_boxes_where_it_was_and_where_it_is() {
        let c = change(Some((64, 64, 32)), Some((160, 64, 32))).unwrap();
        assert_eq!((c.x0, c.x1), (64.0, 192.0));
    }

    #[test]
    fn two_things_moving_apart_are_two_regions_in_one_box() {
        // Squares appear at the far left and the far right of the frame.
        let (a, mut b) = (image(None), image(Some((32, 200, 48))));
        let right = image(Some((560, 200, 48)));
        for (i, px) in right.chunks(3).enumerate() {
            if px == RED {
                b[i * 3..i * 3 + 3].copy_from_slice(&RED);
            }
        }
        let g = Grid::new(W, H);
        let c = g
            .compare(&g.sample(&frame(&a)), &g.sample(&frame(&b)))
            .unwrap();
        assert_eq!(c.regions.len(), 2, "{:?}", c.regions);
        assert_eq!((c.x0, c.x1), (32.0, 608.0), "the union spans both");
        assert!(c.regions.iter().all(|r| r.x1 - r.x0 == 48.0));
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
            regions: vec![Region {
                x0: 200.0,
                y0: 220.0,
                x1: 240.0,
                y1: 260.0,
                amount: 0.01,
            }],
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
