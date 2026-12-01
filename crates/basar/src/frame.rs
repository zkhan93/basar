//! A frame as the camera node sends it (protocol/README.md §2): RGB24 bytes,
//! described by metadata.
//!
//! Every check here turns a frame that would *almost* work into one that
//! fails at once (AD-3): a frame of the wrong size read as the right one, or
//! BGR read as RGB, would feed analysers garbage that still looks like an
//! image. The checks are pure — dora's metadata is turned into a [`Header`]
//! in `node.rs` — so they are tested without a dataflow.

use crate::camera::Camera;

/// The only encoding in protocol version 2.
pub const ENCODING: &str = "rgb8";

/// What the metadata says about a frame, before it is trusted.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub encoding: String,
    pub width: i64,
    pub height: i64,
    /// The camera's frame number; a gap is frames dropped on the way.
    pub seq: i64,
    /// When the sensor captured it, `CLOCK_MONOTONIC` ns on the camera's host.
    /// The only clock (AD-5): every fact about this frame carries it.
    pub captured_ns: i64,
}

/// A frame that passed every check: borrowed pixels, trusted numbers.
pub struct Frame<'a> {
    pub seq: u64,
    pub captured_ns: u64,
    pub width: u16,
    pub height: u16,
    /// RGB24, rows top to bottom, no padding: `width × height × 3` bytes.
    pub pixels: &'a [u8],
}

impl Header {
    /// Checks the header and the pixel buffer against the camera, or says
    /// exactly what is wrong.
    pub fn check<'a>(&self, pixels: &'a [u8], camera: &Camera) -> Result<Frame<'a>, String> {
        if self.encoding != ENCODING {
            return Err(format!(
                "frame encoding is {:?}, protocol 2 has only {ENCODING:?}",
                self.encoding
            ));
        }
        if (self.width, self.height) != (camera.width as i64, camera.height as i64) {
            return Err(format!(
                "frame is {}x{}, camera {} is {}x{}",
                self.width, self.height, camera.id, camera.width, camera.height
            ));
        }
        let expected = camera.width as usize * camera.height as usize * 3;
        if pixels.len() != expected {
            return Err(format!(
                "frame has {} bytes, {}x{} RGB24 is {expected}",
                pixels.len(),
                self.width,
                self.height
            ));
        }
        if self.seq < 0 || self.captured_ns < 0 {
            return Err(format!(
                "frame seq {} / captured_ns {} must not be negative",
                self.seq, self.captured_ns
            ));
        }
        Ok(Frame {
            seq: self.seq as u64,
            captured_ns: self.captured_ns as u64,
            width: camera.width,
            height: camera.height,
            pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera::from_json(
            r#"{"id":"t","resolution":[4,2],
                "intrinsics":{"fx":1,"fy":1,"cx":2,"cy":1}}"#,
        )
        .unwrap()
    }

    fn header() -> Header {
        Header {
            encoding: "rgb8".into(),
            width: 4,
            height: 2,
            seq: 7,
            captured_ns: 1_000,
        }
    }

    #[test]
    fn a_good_frame_passes() {
        let pixels = vec![0u8; 4 * 2 * 3];
        let f = header().check(&pixels, &camera()).unwrap();
        assert_eq!((f.seq, f.captured_ns, f.width, f.height), (7, 1_000, 4, 2));
    }

    #[test]
    fn every_broken_frame_says_what_is_wrong() {
        let pixels = vec![0u8; 24];
        let bgr = Header {
            encoding: "bgr8".into(),
            ..header()
        };
        let wide = Header {
            width: 8,
            ..header()
        };
        let negative = Header {
            seq: -1,
            ..header()
        };
        let cases: [(&Header, &[u8], &str); 4] = [
            (&bgr, &pixels, "encoding"),
            (&wide, &pixels, "8x2"),
            (&header(), &pixels[..23], "23 bytes"),
            (&negative, &pixels, "negative"),
        ];
        for (h, px, needle) in cases {
            let err = h.check(px, &camera()).err().expect("should fail");
            assert!(err.contains(needle), "{err:?} lacks {needle:?}");
        }
    }
}
