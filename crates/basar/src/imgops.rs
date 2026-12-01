//! The few image operations the model nodes need: resize, and the warp that
//! straightens a face before it is fingerprinted. Plain loops over RGB24 —
//! the frames are small, and an imaging library would be most of a binary
//! to do three things.

/// Bilinear resize of RGB24 `w × h` to `dw × dh`.
pub fn resize(rgb: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    let (sx, sy) = (w as f64 / dw as f64, h as f64 / dh as f64);
    let mut out = vec![0u8; dw * dh * 3];
    for y in 0..dh {
        let fy = ((y as f64 + 0.5) * sy - 0.5).clamp(0.0, (h - 1) as f64);
        for x in 0..dw {
            let fx = ((x as f64 + 0.5) * sx - 0.5).clamp(0.0, (w - 1) as f64);
            let px = sample(rgb, w, h, fx, fy);
            out[(y * dw + x) * 3..][..3].copy_from_slice(&px);
        }
    }
    out
}

/// RGB24 `dw × dh` where each output pixel (x, y) is the input at
/// `inv · (x, y, 1)` — `inv` maps output to input. Outside is black.
pub fn warp(rgb: &[u8], w: usize, h: usize, inv: &[f64; 6], dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 3];
    for y in 0..dh {
        for x in 0..dw {
            let (xf, yf) = (x as f64, y as f64);
            let sx = inv[0] * xf + inv[1] * yf + inv[2];
            let sy = inv[3] * xf + inv[4] * yf + inv[5];
            if sx >= 0.0 && sy >= 0.0 && sx <= (w - 1) as f64 && sy <= (h - 1) as f64 {
                out[(y * dw + x) * 3..][..3].copy_from_slice(&sample(rgb, w, h, sx, sy));
            }
        }
    }
    out
}

fn sample(rgb: &[u8], w: usize, h: usize, x: f64, y: f64) -> [u8; 3] {
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (ax, ay) = (x - x0 as f64, y - y0 as f64);
    let at = |xx: usize, yy: usize, c: usize| rgb[(yy * w + xx) * 3 + c] as f64;
    std::array::from_fn(|c| {
        let top = at(x0, y0, c) * (1.0 - ax) + at(x1, y0, c) * ax;
        let bottom = at(x0, y1, c) * (1.0 - ax) + at(x1, y1, c) * ax;
        (top * (1.0 - ay) + bottom * ay).round().clamp(0.0, 255.0) as u8
    })
}

/// The similarity transform (rotation, uniform scale, translation) that maps
/// `src` points onto `dst` best in least squares, as `[a, -b, tx, b, a, ty]`
/// — closed form; what OpenCV's face alignment estimates.
pub fn similarity(src: &[(f64, f64)], dst: &[(f64, f64)]) -> [f64; 6] {
    let n = src.len() as f64;
    let mean = |p: &[(f64, f64)]| {
        let (sx, sy) = p
            .iter()
            .fold((0.0, 0.0), |acc, q| (acc.0 + q.0, acc.1 + q.1));
        (sx / n, sy / n)
    };
    let (ms, md) = (mean(src), mean(dst));
    let (mut num_a, mut num_b, mut den) = (0.0, 0.0, 0.0);
    for (s, d) in src.iter().zip(dst) {
        let (xs, ys, xd, yd) = (s.0 - ms.0, s.1 - ms.1, d.0 - md.0, d.1 - md.1);
        num_a += xs * xd + ys * yd;
        num_b += xs * yd - ys * xd;
        den += xs * xs + ys * ys;
    }
    let (a, b) = (num_a / den, num_b / den);
    let tx = md.0 - (a * ms.0 - b * ms.1);
    let ty = md.1 - (b * ms.0 + a * ms.1);
    [a, -b, tx, b, a, ty]
}

/// The inverse of an affine `[m00, m01, m02, m10, m11, m12]`.
pub fn invert(m: &[f64; 6]) -> [f64; 6] {
    let det = m[0] * m[4] - m[1] * m[3];
    let (i00, i01, i10, i11) = (m[4] / det, -m[1] / det, -m[3] / det, m[0] / det);
    [
        i00,
        i01,
        -(i00 * m[2] + i01 * m[5]),
        i10,
        i11,
        -(i10 * m[2] + i11 * m[5]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_a_flat_image_keeps_its_colour() {
        let img = [10u8, 20, 30].repeat(8 * 6);
        let out = resize(&img, 8, 6, 3, 2);
        assert_eq!(out, [10u8, 20, 30].repeat(6));
    }

    #[test]
    fn similarity_recovers_a_known_transform() {
        // Scale 2, rotate 90°, shift (5, 7): (x, y) → (5 − 2y, 7 + 2x).
        let src = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (2.0, 3.0), (-1.0, 4.0)];
        let dst: Vec<_> = src
            .iter()
            .map(|&(x, y)| (5.0 - 2.0 * y, 7.0 + 2.0 * x))
            .collect();
        let m = similarity(&src, &dst);
        let expect = [0.0, -2.0, 5.0, 2.0, 0.0, 7.0];
        assert!(
            m.iter().zip(expect).all(|(a, b)| (a - b).abs() < 1e-9),
            "{m:?}"
        );
        let back = invert(&m);
        let (x, y) = (5.0 - 2.0 * 3.0, 7.0 + 2.0 * 2.0); // (2, 3) forward
        let (bx, by) = (
            back[0] * x + back[1] * y + back[2],
            back[3] * x + back[4] * y + back[5],
        );
        assert!((bx - 2.0).abs() < 1e-9 && (by - 3.0).abs() < 1e-9);
    }

    #[test]
    fn warp_with_the_identity_copies_and_outside_is_black() {
        let img: Vec<u8> = (0..4 * 4 * 3).map(|i| i as u8).collect();
        assert_eq!(warp(&img, 4, 4, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 4, 4), img);
        let shifted = warp(&img, 4, 4, &[1.0, 0.0, 10.0, 0.0, 1.0, 0.0], 2, 2);
        assert!(shifted.iter().all(|&v| v == 0));
    }
}
