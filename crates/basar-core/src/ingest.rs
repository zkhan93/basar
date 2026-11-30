//! The ingest thread: socket → validated frames → the frame bus.
//!
//! It does nothing else, so it always keeps up: reading a 640×480 frame is
//! a copy, and publishing replaces one pointer. If anything is wrong with
//! the stream it stops and says why; the session loop turns that into an
//! `error` and a non-zero exit (protocol/README.md §2).

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use crate::bus::frame_bus::FrameBus;
use crate::camera::Camera;
use crate::frame;
use crate::health::Stats;

/// How ingest ended.
pub enum End {
    /// The shell closed the socket between frames.
    Closed,
    /// The stream broke a rule, or the socket failed.
    Failed(String),
}

pub fn run(stream: UnixStream, camera: &Camera, bus: &FrameBus, stats: &Arc<Stats>) -> End {
    // One frame is ~1 MB at 640×480; a buffer the size of a frame keeps
    // the reads large without a second copy.
    let mut reader = BufReader::with_capacity(1 << 20, stream);
    let end = loop {
        match frame::read(&mut reader, camera) {
            Ok(Some(f)) => {
                stats.frame(f.seq);
                bus.publish(f);
            }
            Ok(None) => break End::Closed,
            Err(message) => break End::Failed(message),
        }
    };
    bus.close();
    end
}
