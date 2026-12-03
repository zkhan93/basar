//! The models behind the faces and objects nodes, on ONNX Runtime.
//!
//! | model | does | from |
//! | --- | --- | --- |
//! | YuNet (2023mar) | faces: box, score, 5 landmarks | OpenCV model zoo, MIT |
//! | SFace (2021dec) | a face's 128-number fingerprint | OpenCV model zoo, Apache-2.0 |
//! | NanoDet-Plus-m 320 | 80 COCO objects | RangiLyu/nanodet, Apache-2.0 |
//!
//! The hand models (MediaPipe's palm detector and hand landmarks) are in
//! [`crate::hands`], which uses the runtime and helpers here.
//!
//! Chosen by measuring on pi-bot (docs/HARDWARE.md). Pre- and post-processing
//! follow each model's reference code (OpenCV's FaceDetectorYN and
//! FaceRecognizerSF, NanoDet's demo), and were checked against them in
//! Python on a real frame before being written here.
//!
//! ONNX Runtime is not linked in: it is loaded at startup from the library
//! the official `onnxruntime` Python package ships (`--onnxruntime`). The
//! prebuilt static library needs a newer C++ runtime than the Pi's Debian
//! has; the package's library is built to run on old systems (AD-13).

use std::path::Path;

use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;

use crate::imgops;
use crate::track::Detection;

/// ONNX Runtime, loaded once per process.
pub struct Runtime {
    env: ort::environment::Environment,
}

impl Runtime {
    /// Loads `libonnxruntime.so*` from a file, or from the first such file in
    /// a directory (the package's `onnxruntime/capi/`).
    pub fn load(path: &str) -> Result<Runtime, String> {
        let lib = find_library(Path::new(path))?;
        let env = ort::environment::init_from(&lib)
            .map_err(|e| format!("cannot load ONNX Runtime from {}: {e}", lib.display()))?
            .build()
            .map_err(|e| format!("ONNX Runtime: {e}"))?;
        Ok(Runtime { env })
    }

    pub(crate) fn session(&self, model: &Path, threads: usize) -> Result<Session, String> {
        let fail = |e: ort::Error| format!("model {}: {e}", model.display());
        Session::builder(&self.env)
            .map_err(fail)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| fail(e.into()))?
            .with_intra_threads(threads)
            .map_err(|e| fail(e.into()))?
            .commit_from_file(model)
            .map_err(fail)
    }
}

fn find_library(path: &Path) -> Result<std::path::PathBuf, String> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("--onnxruntime {}: {e}", path.display()))?;
    let mut libs: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("libonnxruntime.so"))
        })
        .collect();
    libs.sort();
    libs.into_iter()
        .next()
        .ok_or_else(|| format!("no libonnxruntime.so* in {}", path.display()))
}

/// Runs a session on one float tensor (NCHW, or NHWC for the MediaPipe
/// hand models) and copies out the named outputs.
pub(crate) fn run(
    session: &mut Session,
    input: &str,
    shape: [usize; 4],
    data: Vec<f32>,
    outputs: &[&str],
) -> Result<Vec<Vec<f32>>, String> {
    let tensor = Tensor::from_array((shape, data.into_boxed_slice())).map_err(|e| e.to_string())?;
    let result = session
        .run(ort::inputs![input => tensor])
        .map_err(|e| e.to_string())?;
    outputs
        .iter()
        .map(|name| {
            result[*name]
                .try_extract_tensor::<f32>()
                .map(|(_, v)| v.to_vec())
                .map_err(|e| format!("output {name}: {e}"))
        })
        .collect()
}

/// RGB24 → NCHW floats, channels reordered if `bgr`, `(v − mean) / std`,
/// with `pad_h` extra black rows at the bottom.
fn to_chw(
    rgb: &[u8],
    w: usize,
    h: usize,
    pad_h: usize,
    bgr: bool,
    mean: [f32; 3],
    std: [f32; 3],
) -> Vec<f32> {
    let plane = w * pad_h;
    let mut out = vec![0f32; 3 * plane];
    for c in 0..3 {
        let src = if bgr { 2 - c } else { c };
        let fill = (0.0 - mean[c]) / std[c];
        for (i, v) in out[c * plane..(c + 1) * plane].iter_mut().enumerate() {
            *v = if i < w * h {
                (rgb[i * 3 + src] as f32 - mean[c]) / std[c]
            } else {
                fill
            };
        }
    }
    out
}

/// Greedy non-maximum suppression: indices of boxes kept, best first.
pub fn nms(boxes: &[[f64; 4]], scores: &[f32], threshold: f64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let mut keep: Vec<usize> = Vec::new();
    for i in order {
        if keep
            .iter()
            .all(|&k| crate::track::iou(&boxes[i], &boxes[k]) < threshold)
        {
            keep.push(i);
        }
    }
    keep
}

// ── faces ──────────────────────────────────────────────────────────────────

/// A face in one frame, in pixels: box, score, and five landmarks — the
/// eyes, the nose tip and the mouth corners, image-left first.
#[derive(Debug, Clone)]
pub struct Face {
    pub bbox: [f64; 4],
    pub score: f32,
    pub landmarks: [(f64, f64); 5],
}

pub struct YuNet {
    session: Session,
    threshold: f32,
}

impl YuNet {
    pub fn load(
        rt: &Runtime,
        model: &Path,
        threads: usize,
        threshold: f32,
    ) -> Result<YuNet, String> {
        Ok(YuNet {
            session: rt.session(model, threads)?,
            threshold,
        })
    }

    /// Every face in an RGB24 frame. The model wants BGR, 0–255, with a
    /// height a multiple of 32 (black rows are added; the model's input
    /// size must be dynamic — `tools/fetch-models.sh` makes it so).
    pub fn detect(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<Face>, String> {
        let (pw, ph) = (w.div_ceil(32) * 32, h.div_ceil(32) * 32);
        let src = if pw == w {
            rgb.to_vec()
        } else {
            pad_width(rgb, w, h, pw)
        };
        let data = to_chw(&src, pw, h, ph, true, [0.0; 3], [1.0; 3]);
        let names = [
            "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16",
            "bbox_32", "kps_8", "kps_16", "kps_32",
        ];
        let out = run(&mut self.session, "input", [1, 3, ph, pw], data, &names)?;
        let mut faces = Vec::new();
        for (k, stride) in [8usize, 16, 32].into_iter().enumerate() {
            let (cls, obj, bbox, kps) = (&out[k], &out[3 + k], &out[6 + k], &out[9 + k]);
            let cols = pw / stride;
            let s = stride as f64;
            for i in 0..cls.len() {
                let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
                if score < self.threshold {
                    continue;
                }
                let (r, c) = ((i / cols) as f64, (i % cols) as f64);
                let b = &bbox[i * 4..i * 4 + 4];
                let (cx, cy) = ((c + b[0] as f64) * s, (r + b[1] as f64) * s);
                let (bw, bh) = ((b[2] as f64).exp() * s, (b[3] as f64).exp() * s);
                let p = &kps[i * 10..i * 10 + 10];
                let landmarks = std::array::from_fn(|j| {
                    ((c + p[2 * j] as f64) * s, (r + p[2 * j + 1] as f64) * s)
                });
                faces.push(Face {
                    bbox: [cx - bw / 2.0, cy - bh / 2.0, cx + bw / 2.0, cy + bh / 2.0]
                        .map(|v| v.max(0.0)),
                    score,
                    landmarks,
                });
            }
        }
        let boxes: Vec<_> = faces.iter().map(|f| f.bbox).collect();
        let scores: Vec<_> = faces.iter().map(|f| f.score).collect();
        let keep = nms(&boxes, &scores, 0.3);
        Ok(keep.into_iter().map(|i| faces[i].clone()).collect())
    }
}

fn pad_width(rgb: &[u8], w: usize, h: usize, pw: usize) -> Vec<u8> {
    let mut out = vec![0u8; pw * h * 3];
    for y in 0..h {
        out[y * pw * 3..y * pw * 3 + w * 3].copy_from_slice(&rgb[y * w * 3..(y + 1) * w * 3]);
    }
    out
}

/// Where the five landmarks sit in a 112×112 aligned face — the ArcFace
/// template that SFace was trained on.
const TEMPLATE: [(f64, f64); 5] = [
    (38.2946, 51.6963),
    (73.5318, 51.5014),
    (56.0252, 71.7366),
    (41.5493, 92.3655),
    (70.7299, 92.2041),
];

pub struct SFace {
    session: Session,
}

impl SFace {
    pub const NAME: &'static str = "sface-2021dec";

    pub fn load(rt: &Runtime, model: &Path, threads: usize) -> Result<SFace, String> {
        Ok(SFace {
            session: rt.session(model, threads)?,
        })
    }

    /// The face straightened onto the template, 112×112 RGB24.
    pub fn align(rgb: &[u8], w: usize, h: usize, face: &Face) -> Vec<u8> {
        let to_template = imgops::similarity(&face.landmarks, &TEMPLATE);
        imgops::warp(rgb, w, h, &imgops::invert(&to_template), 112, 112)
    }

    /// The face's fingerprint, scaled to unit length so a dot product is the
    /// cosine similarity. SFace takes RGB, 0–255.
    pub fn embed(
        &mut self,
        rgb: &[u8],
        w: usize,
        h: usize,
        face: &Face,
    ) -> Result<Vec<f32>, String> {
        let aligned = SFace::align(rgb, w, h, face);
        let data = to_chw(&aligned, 112, 112, 112, false, [0.0; 3], [1.0; 3]);
        let mut v = run(&mut self.session, "data", [1, 3, 112, 112], data, &["fc1"])?.remove(0);
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        v.iter_mut().for_each(|x| *x /= norm);
        Ok(v)
    }
}

// ── objects ────────────────────────────────────────────────────────────────

pub const COCO: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

pub struct NanoDet {
    session: Session,
    threshold: f32,
}

impl NanoDet {
    const SIZE: usize = 320;
    const BINS: usize = 8; // reg_max + 1: each side's distance is a distribution

    pub fn load(
        rt: &Runtime,
        model: &Path,
        threads: usize,
        threshold: f32,
    ) -> Result<NanoDet, String> {
        Ok(NanoDet {
            session: rt.session(model, threads)?,
            threshold,
        })
    }

    /// Every COCO object in an RGB24 frame. The frame is resized to 320×320
    /// (the model was trained without keeping the aspect ratio), BGR,
    /// normalised by NanoDet's mean and std.
    pub fn detect(&mut self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<Detection>, String> {
        let n = Self::SIZE;
        let small = imgops::resize(rgb, w, h, n, n);
        let data = to_chw(
            &small,
            n,
            n,
            n,
            true,
            [103.53, 116.28, 123.675],
            [57.375, 57.12, 58.395],
        );
        let pred = run(&mut self.session, "data", [1, 3, n, n], data, &["output"])?.remove(0);
        let per = 80 + 4 * Self::BINS;
        let (sx, sy) = (w as f64 / n as f64, h as f64 / n as f64);
        let mut boxes = Vec::new();
        let mut scores = Vec::new();
        let mut labels = Vec::new();
        let mut i = 0;
        for stride in [8usize, 16, 32, 64] {
            let g = n.div_ceil(stride);
            for gy in 0..g {
                for gx in 0..g {
                    let row = &pred[i * per..(i + 1) * per];
                    i += 1;
                    let (label, &score) = row[..80]
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .expect("80 classes");
                    if score < self.threshold {
                        continue;
                    }
                    let d: [f64; 4] = std::array::from_fn(|side| {
                        let bins = &row[80 + side * Self::BINS..80 + (side + 1) * Self::BINS];
                        let max = bins.iter().cloned().fold(f32::MIN, f32::max);
                        let e: Vec<f32> = bins.iter().map(|b| (b - max).exp()).collect();
                        let sum: f32 = e.iter().sum();
                        e.iter()
                            .enumerate()
                            .map(|(k, v)| k as f32 * v / sum)
                            .sum::<f32>() as f64
                            * stride as f64
                    });
                    let (cx, cy) = ((gx * stride) as f64, (gy * stride) as f64);
                    boxes.push([
                        ((cx - d[0]) * sx).max(0.0),
                        ((cy - d[1]) * sy).max(0.0),
                        ((cx + d[2]) * sx).min(w as f64),
                        ((cy + d[3]) * sy).min(h as f64),
                    ]);
                    scores.push(score);
                    labels.push(label);
                }
            }
        }
        // Suppress within each class only: a person may stand in front of a tv.
        let mut out = Vec::new();
        for (class, name) in COCO.iter().enumerate() {
            let idx: Vec<usize> = (0..labels.len()).filter(|&k| labels[k] == class).collect();
            if idx.is_empty() {
                continue;
            }
            let b: Vec<_> = idx.iter().map(|&k| boxes[k]).collect();
            let s: Vec<_> = idx.iter().map(|&k| scores[k]).collect();
            for keep in nms(&b, &s, 0.5) {
                out.push(Detection {
                    follows: None,
                    bbox: b[keep],
                    score: s[keep],
                    label: name.to_string(),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nms_keeps_the_best_of_overlapping_boxes() {
        let boxes = [
            [0.0, 0.0, 10.0, 10.0],
            [1.0, 1.0, 11.0, 11.0],
            [50.0, 50.0, 60.0, 60.0],
        ];
        assert_eq!(nms(&boxes, &[0.5, 0.9, 0.7], 0.3), vec![1, 2]);
    }

    #[test]
    fn chw_reorders_channels_normalises_and_pads() {
        let rgb = [10u8, 20, 30]; // one pixel
        let v = to_chw(&rgb, 1, 1, 2, true, [0.0; 3], [10.0; 3]);
        // planes B, G, R; the padded second row is 0 ((0 − 0) / 10).
        assert_eq!(v, vec![3.0, 0.0, 2.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn aligning_a_face_already_on_the_template_is_the_identity() {
        let img: Vec<u8> = (0..112 * 112 * 3).map(|i| (i % 251) as u8).collect();
        let face = Face {
            bbox: [0.0, 0.0, 112.0, 112.0],
            score: 1.0,
            landmarks: TEMPLATE,
        };
        assert_eq!(SFace::align(&img, 112, 112, &face), img);
    }
}
