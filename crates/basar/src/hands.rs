//! Hands: MediaPipe's two hand models on ONNX Runtime (PLAN.md phase B).
//!
//! | model | does | from |
//! | --- | --- | --- |
//! | palm detection (2023feb) | palms: box, 7 keypoints, score — 192×192 | OpenCV model zoo, Apache-2.0 |
//! | hand landmarks (2023feb) | 21 points, presence, left/right — 224×224 crop | OpenCV model zoo, Apache-2.0 |
//!
//! MediaPipe's own pipeline, in its own order: the palm detector finds a hand
//! (a palm is rigid and square, so it is found more reliably than a whole
//! hand with its fingers anywhere); a square region around it, turned so the
//! fingers point up, is cut out and the landmark model finds 21 points in it.
//! Next frame, the points themselves give the region — the palm detector
//! runs again only when a hand is lost or to look for another one. That is
//! what makes following a hand cheap.
//!
//! The region is one affine map, [`Roi::to_image`], from the 224×224 crop to
//! the frame: the crop is warped through it, and the landmarks come back
//! through it. The OpenCV zoo's reference (`mp_handpose.py`) gets the same
//! crop in five steps — crop, pad, rotate, crop, resize — and undoes them in
//! five more; the maths here is MediaPipe's (`RectTransformationCalculator`
//! and `HandLandmarksToRectCalculator` constants), written as one warp.
//!
//! Both models take RGB, NHWC, 0–1.

use std::path::Path;

use ort::session::Session;

use crate::imgops;
use crate::models::{nms, run, Runtime};

/// The landmarks, in MediaPipe's order.
pub const WRIST: usize = 0;
pub const INDEX_MCP: usize = 5;
pub const MIDDLE_MCP: usize = 9;
pub const RING_MCP: usize = 13;

/// One palm in a frame, in frame pixels.
#[derive(Debug, Clone)]
pub struct Palm {
    pub bbox: [f64; 4],
    /// Wrist centre, then the bases of the index, middle, ring and little
    /// fingers, then two thumb points.
    pub keypoints: [(f64, f64); 7],
    pub score: f32,
}

/// A turned square in the frame: where a hand is looked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Roi {
    pub cx: f64,
    pub cy: f64,
    pub size: f64,
    /// Radians. The crop's "up" is the frame direction `(sin, −cos)`: 0 is a
    /// hand with its fingers up, π/2 one pointing right.
    pub angle: f64,
}

/// A hand found in a region.
#[derive(Debug, Clone)]
pub struct Hand {
    /// 21 points: x, y in frame pixels; z, depth relative to the wrist, in
    /// the same pixel scale (smaller is nearer the camera).
    pub landmarks: [[f64; 3]; 21],
    /// How sure the model is that this is a hand at all, 0–1.
    pub presence: f32,
    /// The model's left/right score, 0–1: ≥ 0.5 is the person's right hand.
    /// Read it with [`Hand::side`].
    pub handedness: f32,
}

/// The angle that turns the crop's "up" onto the frame direction `from → to`.
fn angle_of(from: (f64, f64), to: (f64, f64)) -> f64 {
    (to.0 - from.0).atan2(-(to.1 - from.1))
}

impl Roi {
    pub const CROP: usize = 224;

    /// MediaPipe's palm → hand region: turned by wrist → middle-finger base,
    /// moved half a palm towards the fingers, 2.6 palms across.
    pub fn from_palm(p: &Palm) -> Roi {
        let angle = angle_of(p.keypoints[0], p.keypoints[2]);
        let (w, h) = (p.bbox[2] - p.bbox[0], p.bbox[3] - p.bbox[1]);
        let (cx, cy) = ((p.bbox[0] + p.bbox[2]) / 2.0, (p.bbox[1] + p.bbox[3]) / 2.0);
        let up = (angle.sin(), -angle.cos());
        Roi {
            cx: cx + 0.5 * h * up.0,
            cy: cy + 0.5 * h * up.1,
            size: w.max(h) * 2.6,
            angle,
        }
    }

    /// MediaPipe's landmarks → next region: turned by the wrist → the middle
    /// of the finger bases, the box of all 21 points in that turned frame,
    /// moved a tenth towards the fingers, twice across.
    pub fn from_landmarks(l: &[[f64; 3]; 21]) -> Roi {
        let p = |i: usize| (l[i][0], l[i][1]);
        let (i, m, r) = (p(INDEX_MCP), p(MIDDLE_MCP), p(RING_MCP));
        let knuckles = (
            ((i.0 + r.0) / 2.0 + m.0) / 2.0,
            ((i.1 + r.1) / 2.0 + m.1) / 2.0,
        );
        let angle = angle_of(p(WRIST), knuckles);
        let (s, c) = angle.sin_cos();
        // Into the turned frame (x along the crop's right, y along its down).
        let turned: Vec<(f64, f64)> = l
            .iter()
            .map(|q| (q[0] * c + q[1] * s, -q[0] * s + q[1] * c))
            .collect();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for &(x, y) in &turned {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let (w, h) = (x1 - x0, y1 - y0);
        // The centre, moved −0.1 h along the crop's y (towards the fingers).
        let (tx, ty) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0 - 0.1 * h);
        Roi {
            cx: tx * c - ty * s,
            cy: tx * s + ty * c,
            size: w.max(h) * 2.0,
            angle,
        }
    }

    /// The affine map from crop pixels (0–224) to frame pixels.
    pub fn to_image(&self) -> [f64; 6] {
        let k = self.size / Self::CROP as f64;
        let (s, c) = self.angle.sin_cos();
        let half = Self::CROP as f64 / 2.0;
        [
            k * c,
            -k * s,
            self.cx - half * k * c + half * k * s,
            k * s,
            k * c,
            self.cy - half * k * s - half * k * c,
        ]
    }
}

impl Hand {
    /// The box around the 21 points, in frame pixels.
    pub fn bbox(&self) -> [f64; 4] {
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in &self.landmarks {
            b = [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ];
        }
        b
    }

    /// Which of the person's hands this is, and how sure. MediaPipe's docs
    /// say the model expects mirrored (selfie) images, which would flip it
    /// for this unmirrored camera — but measured, it does not need flipping:
    /// with the user's right hand raised, the score was ≥ 0.5 ("right") in
    /// 58 of 80 poses, median 0.91 (2026-12-03, BUILD-LOG). It flickers
    /// frame to frame, so a consumer should take the majority over a track.
    pub fn side(&self) -> (&'static str, f32) {
        if self.handedness >= 0.5 {
            ("right", self.handedness)
        } else {
            ("left", 1.0 - self.handedness)
        }
    }
}

/// The palm detector's 2016 anchor centres, 0–1: a 24×24 grid with 2 anchors
/// a cell (stride 8), then 12×12 with 6 (three layers of stride 16), all of
/// size 1 — MediaPipe's SSD options for this model. Generated rather than
/// copied: identical to the reference's table to 1e-7 (checked 2026-12-03).
fn anchors() -> Vec<(f32, f32)> {
    let mut a = Vec::with_capacity(2016);
    for (cells, per) in [(24usize, 2usize), (12, 6)] {
        for y in 0..cells {
            for x in 0..cells {
                let c = (
                    (x as f32 + 0.5) / cells as f32,
                    (y as f32 + 0.5) / cells as f32,
                );
                a.extend(std::iter::repeat_n(c, per));
            }
        }
    }
    a
}

/// RGB24 → NHWC floats, 0–1.
fn to_nhwc(rgb: &[u8]) -> Vec<f32> {
    rgb.iter().map(|&v| v as f32 / 255.0).collect()
}

pub struct PalmDetector {
    session: Session,
    threshold: f32,
    anchors: Vec<(f32, f32)>,
}

impl PalmDetector {
    pub const NAME: &'static str = "palm-detection-mediapipe-2023feb";
    const SIZE: usize = 192;

    pub fn load(
        rt: &Runtime,
        model: &Path,
        threads: usize,
        threshold: f32,
    ) -> Result<Self, String> {
        Ok(PalmDetector {
            session: rt.session(model, threads)?,
            threshold,
            anchors: anchors(),
        })
    }

    /// Palms in an RGB24 frame. The frame is letterboxed into 192×192 (its
    /// long side fits, black bars on the short), as the reference does.
    pub fn detect(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<Palm>, String> {
        let n = Self::SIZE as f64;
        let scale = n / w.max(h) as f64;
        let (pad_x, pad_y) = ((n - w as f64 * scale) / 2.0, (n - h as f64 * scale) / 2.0);
        // Letterbox pixel → frame pixel; the warp resizes and pads in one.
        let to_frame = [
            1.0 / scale,
            0.0,
            -pad_x / scale,
            0.0,
            1.0 / scale,
            -pad_y / scale,
        ];
        let boxed = imgops::warp(rgb, w, h, &to_frame, Self::SIZE, Self::SIZE);
        let shape = [1, Self::SIZE, Self::SIZE, 3];
        let out = run(
            &mut self.session,
            "input_1",
            shape,
            to_nhwc(&boxed),
            &["Identity", "Identity_1"],
        )?;
        let (reg, logits) = (&out[0], &out[1]);
        // Letterbox fraction (0–1) → frame pixel.
        let px = |x: f64, y: f64| ((x * n - pad_x) / scale, (y * n - pad_y) / scale);
        let mut palms = Vec::new();
        for (i, &(ax, ay)) in self.anchors.iter().enumerate() {
            let score = 1.0 / (1.0 + (-logits[i]).exp());
            if score < self.threshold {
                continue;
            }
            let r = &reg[i * 18..i * 18 + 18];
            let at = |dx: f32, dy: f32| ((dx / 192.0 + ax) as f64, (dy / 192.0 + ay) as f64);
            let (cx, cy) = at(r[0], r[1]);
            let (bw, bh) = ((r[2] / 192.0) as f64, (r[3] / 192.0) as f64);
            let (x0, y0) = px(cx - bw / 2.0, cy - bh / 2.0);
            let (x1, y1) = px(cx + bw / 2.0, cy + bh / 2.0);
            let keypoints = std::array::from_fn(|k| {
                let (x, y) = at(r[4 + 2 * k], r[5 + 2 * k]);
                px(x, y)
            });
            palms.push(Palm {
                bbox: [x0, y0, x1, y1],
                keypoints,
                score,
            });
        }
        let boxes: Vec<_> = palms.iter().map(|p| p.bbox).collect();
        let scores: Vec<_> = palms.iter().map(|p| p.score).collect();
        let keep = nms(&boxes, &scores, 0.3);
        Ok(keep.into_iter().map(|i| palms[i].clone()).collect())
    }
}

pub struct HandLandmarker {
    session: Session,
}

impl HandLandmarker {
    pub const NAME: &'static str = "handpose-estimation-mediapipe-2023feb";

    pub fn load(rt: &Runtime, model: &Path, threads: usize) -> Result<Self, String> {
        Ok(HandLandmarker {
            session: rt.session(model, threads)?,
        })
    }

    /// The hand in a region of an RGB24 frame, whatever the model's presence
    /// score — the caller decides what is a hand.
    pub fn estimate(&mut self, rgb: &[u8], w: usize, h: usize, roi: &Roi) -> Result<Hand, String> {
        let n = Roi::CROP;
        let m = roi.to_image();
        let crop = imgops::warp(rgb, w, h, &m, n, n);
        let names = ["Identity", "Identity_1", "Identity_2"];
        let out = run(
            &mut self.session,
            "input_1",
            [1, n, n, 3],
            to_nhwc(&crop),
            &names,
        )?;
        let k = roi.size / n as f64;
        let landmarks = std::array::from_fn(|j| {
            let (x, y, z) = (
                out[0][3 * j] as f64,
                out[0][3 * j + 1] as f64,
                out[0][3 * j + 2] as f64,
            );
            [
                m[0] * x + m[1] * y + m[2],
                m[3] * x + m[4] * y + m[5],
                z * k,
            ]
        });
        Ok(Hand {
            landmarks,
            presence: out[1][0],
            handedness: out[2][0],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn anchors_are_the_reference_grid() {
        let a = anchors();
        assert_eq!(a.len(), 2016);
        assert_eq!(a[0], (0.5 / 24.0, 0.5 / 24.0));
        assert_eq!(a[1], a[0], "two anchors a cell at stride 8");
        assert_eq!(a[1152], (0.5 / 12.0, 0.5 / 12.0), "then the 12×12 grid");
        assert_eq!(a[2015], (11.5 / 12.0, 11.5 / 12.0));
    }

    fn palm(wrist: (f64, f64), middle: (f64, f64)) -> Palm {
        Palm {
            bbox: [90.0, 90.0, 110.0, 110.0],
            keypoints: [
                wrist,
                (0.0, 0.0),
                middle,
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 0.0),
            ],
            score: 1.0,
        }
    }

    #[test]
    fn a_palm_with_fingers_up_gives_an_upright_region_above_it() {
        let r = Roi::from_palm(&palm((100.0, 110.0), (100.0, 90.0)));
        assert!(close(r.angle, 0.0));
        assert!(close(r.cx, 100.0) && close(r.cy, 90.0), "{r:?}"); // half a palm up
        assert!(close(r.size, 52.0));
    }

    #[test]
    fn a_hand_pointing_right_turns_the_region_a_quarter() {
        let r = Roi::from_palm(&palm((90.0, 100.0), (110.0, 100.0)));
        assert!(close(r.angle, std::f64::consts::FRAC_PI_2));
        assert!(close(r.cx, 110.0) && close(r.cy, 100.0), "{r:?}"); // half a palm right
    }

    #[test]
    fn the_crop_maps_onto_the_region_and_its_top_is_towards_the_fingers() {
        let r = Roi {
            cx: 300.0,
            cy: 200.0,
            size: 112.0,
            angle: std::f64::consts::FRAC_PI_2,
        };
        let m = r.to_image();
        let at = |x: f64, y: f64| (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
        let (cx, cy) = at(112.0, 112.0);
        assert!(close(cx, 300.0) && close(cy, 200.0));
        let (tx, ty) = at(112.0, 0.0); // the middle of the crop's top edge
        assert!(close(tx, 356.0) && close(ty, 200.0), "({tx}, {ty})"); // to the right
    }

    #[test]
    fn landmarks_give_back_a_region_around_and_above_them() {
        // An upright hand: wrist at the bottom, knuckles 40 px above.
        let mut l = [[0.0; 3]; 21];
        for (j, p) in l.iter_mut().enumerate() {
            *p = [
                90.0 + (j % 5) as f64 * 5.0,
                100.0 - (j / 5) as f64 * 15.0,
                0.0,
            ];
        }
        l[WRIST] = [100.0, 120.0, 0.0];
        for k in [INDEX_MCP, MIDDLE_MCP, RING_MCP] {
            l[k] = [100.0, 80.0, 0.0];
        }
        let r = Roi::from_landmarks(&l);
        assert!(r.angle.abs() < 1e-9, "upright: {r:?}");
        let hand = Hand {
            landmarks: l,
            presence: 1.0,
            handedness: 0.0,
        };
        let b = hand.bbox();
        assert!(
            r.cx > b[0] && r.cx < b[2] && r.cy < (b[1] + b[3]) / 2.0,
            "{r:?} {b:?}"
        );
        assert!(close(r.size, 2.0 * (b[3] - b[1]).max(b[2] - b[0])));
    }
}
