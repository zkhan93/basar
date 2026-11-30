//! One frame on the wire (protocol/README.md §2): a 32-byte header, then RGB24.
//!
//! Every check here turns a stream that would *almost* work into one that
//! fails at once (AD-3): a frame of the wrong size read as the right one, or
//! a stream that slipped by a few bytes, would feed analysers garbage that
//! still looks like an image.

use std::io::{self, Read};

use crate::camera::Camera;

pub const HEADER_LEN: usize = 32;
const MAGIC: &[u8; 4] = b"BSR1";

/// A frame as the analysers see it. Shared read-only through the frame bus.
#[derive(Debug)]
#[allow(dead_code)] // the pixels' first reader is the motion analyser (step 3)
pub struct Frame {
    /// The shell's frame number; a gap is frames the shell dropped.
    pub seq: u32,
    /// When the sensor captured it, `CLOCK_MONOTONIC` ns on the shell's host.
    /// The only clock (AD-5): every fact about this frame carries it.
    pub captured_ns: u64,
    pub width: u16,
    pub height: u16,
    /// Bytes per row, ≥ width × 3.
    pub stride: usize,
    /// RGB24, rows top to bottom.
    pub pixels: Vec<u8>,
}

/// Reads the next frame, checking it against the camera it claims to be from.
///
/// `Ok(None)` is a clean end: the stream closed *between* frames. Closing in
/// the middle of one is an error, as is anything §2 forbids.
pub fn read(reader: &mut impl Read, camera: &Camera) -> Result<Option<Frame>, String> {
    let mut header = [0u8; HEADER_LEN];
    match read_full(reader, &mut header) {
        Ok(0) => return Ok(None),
        Ok(n) if n < HEADER_LEN => return Err("the frame socket closed mid-header".into()),
        Ok(_) => {}
        Err(e) => return Err(format!("frame socket: {e}")),
    }

    let u16_at = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let u64_at = |i: usize| u64::from_le_bytes(header[i..i + 8].try_into().unwrap());

    if &header[0..4] != MAGIC {
        return Err(format!(
            "bad magic {:?}: the frame stream is out of step",
            String::from_utf8_lossy(&header[0..4])
        ));
    }
    let (seq, captured_ns) = (u32_at(4), u64_at(8));
    let (width, height) = (u16_at(16), u16_at(18));
    let (stride, bytes, flags) = (u32_at(20) as usize, u32_at(24) as usize, u32_at(28));

    if flags != 0 {
        return Err(format!(
            "frame flags {flags:#x} are not supported in protocol 1"
        ));
    }
    if (width, height) != (camera.width, camera.height) {
        return Err(format!(
            "frame is {width}x{height}, but camera.json says {}x{}",
            camera.width, camera.height
        ));
    }
    if stride < width as usize * 3 || bytes != stride * height as usize {
        return Err(format!(
            "stride {stride} and length {bytes} do not describe a {width}x{height} RGB24 frame"
        ));
    }

    let mut pixels = vec![0u8; bytes];
    match read_full(reader, &mut pixels) {
        Ok(n) if n == bytes => {}
        Ok(_) => return Err("the frame socket closed mid-frame".into()),
        Err(e) => return Err(format!("frame socket: {e}")),
    }
    Ok(Some(Frame {
        seq,
        captured_ns,
        width,
        height,
        stride,
        pixels,
    }))
}

/// Like `read_exact`, but reports how much arrived before the end, so a
/// clean close (nothing) can be told from a torn frame (something).
fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn camera() -> Camera {
        Camera::from_json(
            r#"{"id": "t", "resolution": [4, 2],
                "intrinsics": {"fx": 4, "fy": 4, "cx": 2, "cy": 1}}"#,
        )
        .unwrap()
    }

    pub(crate) fn encode(
        seq: u32,
        ns: u64,
        w: u16,
        h: u16,
        magic: &[u8; 4],
        flags: u32,
    ) -> Vec<u8> {
        let stride = w as u32 * 3;
        let bytes = stride * h as u32;
        let mut out = Vec::new();
        out.extend_from_slice(magic);
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&ns.to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&stride.to_le_bytes());
        out.extend_from_slice(&bytes.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend((0..bytes).map(|i| i as u8));
        out
    }

    #[test]
    fn reads_frames_until_a_clean_end() {
        let mut wire = encode(7, 123, 4, 2, MAGIC, 0);
        wire.extend(encode(9, 456, 4, 2, MAGIC, 0));
        let mut r = wire.as_slice();
        let a = read(&mut r, &camera()).unwrap().unwrap();
        assert_eq!((a.seq, a.captured_ns, a.pixels.len()), (7, 123, 24));
        let b = read(&mut r, &camera()).unwrap().unwrap();
        assert_eq!((b.seq, b.captured_ns), (9, 456));
        assert!(read(&mut r, &camera()).unwrap().is_none());
    }

    #[test]
    fn every_broken_stream_is_an_error() {
        let cam = camera();
        let cases = [
            (encode(0, 0, 4, 2, b"XXXX", 0), "magic"),
            (encode(0, 0, 2, 4, MAGIC, 0), "4x2"),
            (encode(0, 0, 4, 2, MAGIC, 1), "flags"),
            (encode(0, 0, 4, 2, MAGIC, 0)[..10].to_vec(), "mid-header"),
            (encode(0, 0, 4, 2, MAGIC, 0)[..40].to_vec(), "mid-frame"),
        ];
        for (wire, expect) in cases {
            let err = read(&mut wire.as_slice(), &cam).unwrap_err();
            assert!(err.contains(expect), "{err:?} should mention {expect:?}");
        }
    }
}
