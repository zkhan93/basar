//! YUV 4:2:0 (I420) → RGB24, for camera nodes whose camera speaks YUV.
//!
//! The contract has one pixel format, RGB24 (AD-3), and converting into it
//! is the camera node's job, once — never an analyser's. Cameras on the Pi
//! deliver I420 cheaply (it is the ISP's native output), so this is the
//! conversion every Pi frame goes through.
//!
//! BT.601, limited range (Y 16–235): what libcamera produces for video at
//! these sizes. Integer maths, 8-bit fixed point — the standard
//! coefficients ×256 — because it runs on every pixel of every frame on a
//! Pi, and floats would cost three times as much for no visible difference.

/// Bytes in one I420 frame: a full-size Y plane, then U and V at half
/// width and half height.
pub fn i420_len(width: usize, height: usize) -> usize {
    width * height + 2 * (width.div_ceil(2) * height.div_ceil(2))
}

/// Converts one I420 frame into `rgb` (`width × height × 3` bytes).
pub fn i420_to_rgb(yuv: &[u8], width: usize, height: usize, rgb: &mut [u8]) {
    assert_eq!(yuv.len(), i420_len(width, height), "I420 length");
    assert_eq!(rgb.len(), width * height * 3, "RGB length");
    let cw = width.div_ceil(2);
    let (y_plane, chroma) = yuv.split_at(width * height);
    let (u_plane, v_plane) = chroma.split_at(cw * height.div_ceil(2));
    for row in 0..height {
        let (ys, cs) = (row * width, (row / 2) * cw);
        for col in 0..width {
            let c = y_plane[ys + col] as i32 - 16;
            let d = u_plane[cs + col / 2] as i32 - 128;
            let e = v_plane[cs + col / 2] as i32 - 128;
            let i = (ys + col) * 3;
            rgb[i] = clamp((298 * c + 409 * e + 128) >> 8);
            rgb[i + 1] = clamp((298 * c - 100 * d - 208 * e + 128) >> 8);
            rgb[i + 2] = clamp((298 * c + 516 * d + 128) >> 8);
        }
    }
}

fn clamp(x: i32) -> u8 {
    x.clamp(0, 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A uniform I420 frame of one (Y, U, V).
    fn uniform(w: usize, h: usize, y: u8, u: u8, v: u8) -> Vec<u8> {
        let mut f = vec![y; w * h];
        f.extend(std::iter::repeat_n(u, w.div_ceil(2) * h.div_ceil(2)));
        f.extend(std::iter::repeat_n(v, w.div_ceil(2) * h.div_ceil(2)));
        f
    }

    fn convert(y: u8, u: u8, v: u8) -> [u8; 3] {
        let mut rgb = vec![0; 4 * 2 * 3];
        i420_to_rgb(&uniform(4, 2, y, u, v), 4, 2, &mut rgb);
        [rgb[0], rgb[1], rgb[2]]
    }

    #[test]
    fn black_white_and_grey_have_no_colour() {
        assert_eq!(convert(16, 128, 128), [0, 0, 0]);
        assert_eq!(convert(235, 128, 128), [255, 255, 255]);
        let [r, g, b] = convert(126, 128, 128);
        assert!(r == g && g == b && (127..=129).contains(&r), "{r} {g} {b}");
    }

    #[test]
    fn pure_red_comes_back_red() {
        // BT.601 limited-range red: Y 81, U 90, V 240.
        let [r, g, b] = convert(81, 90, 240);
        assert!(r > 250 && g < 5 && b < 5, "{r} {g} {b}");
    }

    #[test]
    fn odd_sizes_round_the_chroma_planes_up() {
        assert_eq!(i420_len(640, 480), 640 * 480 * 3 / 2);
        assert_eq!(i420_len(3, 3), 9 + 2 * 4);
        let mut rgb = vec![0; 3 * 3 * 3];
        i420_to_rgb(&uniform(3, 3, 235, 128, 128), 3, 3, &mut rgb);
        assert!(rgb.iter().all(|&x| x == 255));
    }
}
