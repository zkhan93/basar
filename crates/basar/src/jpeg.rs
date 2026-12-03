//! JPEG frames for the hop between machines (protocol/README.md §2.3, AD-15).
//!
//! Two halves, one per end of the network:
//!
//! * **[`next_jpeg`]**, for the camera node: rpicam-vid's MJPEG on stdout is
//!   JPEGs back to back with nothing between them, so a frame is found by
//!   walking the JPEG's own structure — marker segments with lengths up to
//!   the scan, then the entropy-coded data up to the next real marker. Not by
//!   searching for the end-of-image bytes `FF D9`: they may also sit inside
//!   an embedded thumbnail or a metadata segment, and a search would cut the
//!   frame there.
//! * **[`decode`]**, for `basar-decode`: one JPEG → the contract's RGB24
//!   (AD-3), checked against the camera's size.

use std::io::{self, BufRead};

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

const SOI: u8 = 0xD8;
const EOI: u8 = 0xD9;
const SOS: u8 = 0xDA;

/// The next whole JPEG from a stream of them, SOI to EOI inclusive;
/// `Ok(None)` at a clean end of the stream (between frames). Bytes before
/// a frame's SOI are skipped, so a reader that started mid-frame finds the
/// next one.
pub fn next_jpeg(r: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    // Find SOI: FF D8.
    let mut prev = None;
    loop {
        let Some(b) = byte(r)? else {
            return Ok(None);
        };
        if prev == Some(0xFF) && b == SOI {
            break;
        }
        prev = Some(b);
    }
    let mut out = Vec::with_capacity(64 * 1024);
    out.extend_from_slice(&[0xFF, SOI]);
    let mut marker = next_marker(r, &mut out)?;
    loop {
        match marker {
            EOI => return Ok(Some(out)),
            // Restart markers and TEM stand alone: no length.
            0xD0..=0xD7 | 0x01 => marker = next_marker(r, &mut out)?,
            _ => {
                let hi = need(r)?;
                let lo = need(r)?;
                out.extend_from_slice(&[hi, lo]);
                let len = u16::from_be_bytes([hi, lo]) as usize;
                if len < 2 {
                    return Err(bad(format!("segment FF{marker:02X} has length {len}")));
                }
                let start = out.len();
                out.resize(start + len - 2, 0);
                r.read_exact(&mut out[start..])?;
                marker = if marker == SOS {
                    entropy_data(r, &mut out)?
                } else {
                    next_marker(r, &mut out)?
                };
            }
        }
    }
}

/// After a segment: the next marker's code (FF fill bytes allowed), both
/// bytes appended to `out`.
fn next_marker(r: &mut impl BufRead, out: &mut Vec<u8>) -> io::Result<u8> {
    let b = need(r)?;
    if b != 0xFF {
        return Err(bad(format!("expected a marker, found {b:#04X}")));
    }
    out.push(0xFF);
    loop {
        match need(r)? {
            0xFF => {} // fill
            code => {
                out.push(code);
                return Ok(code);
            }
        }
    }
}

/// The scan's entropy-coded data, appended to `out`, up to and including the
/// first real marker: an FF followed by anything but 00 (a stuffed FF) or a
/// restart marker (which belongs to the data). Returns that marker's code.
fn entropy_data(r: &mut impl BufRead, out: &mut Vec<u8>) -> io::Result<u8> {
    loop {
        let b = need(r)?;
        out.push(b);
        if b != 0xFF {
            continue;
        }
        let mut code = need(r)?;
        while code == 0xFF {
            code = need(r)?; // fill before a marker
        }
        out.push(code);
        match code {
            0x00 | 0xD0..=0xD7 => {}
            code => return Ok(code),
        }
    }
}

fn byte(r: &mut impl BufRead) -> io::Result<Option<u8>> {
    let buf = r.fill_buf()?;
    let Some(&b) = buf.first() else {
        return Ok(None);
    };
    r.consume(1);
    Ok(Some(b))
}

/// A byte inside a frame: the stream ending here is a cut-off frame.
fn need(r: &mut impl BufRead) -> io::Result<u8> {
    byte(r)?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "JPEG cut off"))
}

fn bad(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Decodes one JPEG into `rgb` (RGB24, `width × height × 3` bytes), or says
/// why it cannot: not a JPEG, or not the camera's size.
pub fn decode(jpeg: &[u8], width: usize, height: usize, rgb: &mut [u8]) -> Result<(), String> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    decoder
        .decode_headers()
        .map_err(|e| format!("frame is not a JPEG: {e:?}"))?;
    let info = decoder.info().ok_or("frame is not a JPEG: no header")?;
    if (info.width as usize, info.height as usize) != (width, height) {
        return Err(format!(
            "JPEG is {}x{}, the camera is {width}x{height}",
            info.width, info.height
        ));
    }
    let need = width * height * 3;
    if rgb.len() != need {
        return Err(format!("RGB buffer is {} bytes, not {need}", rgb.len()));
    }
    decoder
        .decode_into(rgb)
        .map_err(|e| format!("JPEG does not decode: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal hand-made stream: SOI, an APP0 whose payload contains a fake
    /// EOI (as an embedded thumbnail would), SOS, entropy data with a stuffed
    /// FF and a restart marker, EOI.
    fn fake(tag: u8) -> Vec<u8> {
        let mut v = vec![0xFF, SOI];
        v.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x06, 0xFF, EOI, tag, 0x00]);
        v.extend_from_slice(&[0xFF, SOS, 0x00, 0x03, 0x01]);
        v.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD3, 0x56]);
        v.extend_from_slice(&[0xFF, EOI]);
        v
    }

    #[test]
    fn frames_back_to_back_come_out_whole() {
        let mut stream = vec![0x00, 0x42]; // junk before the first frame
        stream.extend(fake(1));
        stream.extend(fake(2));
        let mut r = io::BufReader::new(&stream[..]);
        assert_eq!(next_jpeg(&mut r).unwrap().unwrap(), fake(1));
        assert_eq!(next_jpeg(&mut r).unwrap().unwrap(), fake(2));
        assert_eq!(next_jpeg(&mut r).unwrap(), None);
    }

    #[test]
    fn a_cut_off_frame_is_an_error_not_a_frame() {
        let f = fake(1);
        let mut r = io::BufReader::new(&f[..f.len() - 3]);
        assert!(next_jpeg(&mut r).is_err());
    }

    #[test]
    fn garbage_does_not_decode() {
        let mut rgb = vec![0; 4 * 2 * 3];
        let err = decode(&fake(1), 4, 2, &mut rgb).unwrap_err();
        assert!(err.contains("JPEG"), "{err}");
    }
}

#[cfg(test)]
mod real {
    use super::*;

    /// 16×8, red on the left half, green on the right, written by Pillow
    /// at quality 95 — a real encoder's output, structure and all.
    const TWO: &[u8] = include_bytes!("testdata/two-colours-16x8.jpg");

    #[test]
    fn a_real_jpeg_splits_and_decodes_to_its_colours() {
        let mut stream = TWO.to_vec();
        stream.extend_from_slice(TWO);
        let mut r = io::BufReader::new(&stream[..]);
        let one = next_jpeg(&mut r).unwrap().unwrap();
        assert_eq!(one, TWO);
        assert_eq!(next_jpeg(&mut r).unwrap().unwrap(), TWO);

        let mut rgb = vec![0u8; 16 * 8 * 3];
        decode(&one, 16, 8, &mut rgb).unwrap();
        let px = |x: usize, y: usize| &rgb[(y * 16 + x) * 3..][..3];
        let near = |a: &[u8], b: [u8; 3]| a.iter().zip(b).all(|(&p, q)| p.abs_diff(q) < 20);
        assert!(near(px(2, 4), [200, 30, 40]), "{:?}", px(2, 4));
        assert!(near(px(13, 4), [20, 180, 60]), "{:?}", px(13, 4));
        assert!(decode(&one, 32, 8, &mut rgb).unwrap_err().contains("16x8"));
    }
}
