//! `basar-camera-libcamera` — the camera node for a Raspberry Pi camera.
//!
//! ```text
//! outputs: frame   RGB24 or JPEG + {encoding, width, height, seq, captured_ns}
//!          event   ready · health every 2 s · error · bye
//! args:    --camera <camera.json> [--fps 15] [--command libcamera-vid]
//!          [--encoding rgb8|jpeg] [--quality 80]
//!          [--extra "<more capture-tool args>"]    e.g. "--autofocus-mode continuous"
//! ```
//!
//! **`--encoding jpeg`** (AD-15): when the analysers are on another machine,
//! the tool encodes MJPEG and each JPEG is sent as it came, untouched — the
//! Pi neither converts nor re-encodes a pixel, and a frame is ~40 KB on the
//! network instead of 691 KB. `basar-decode`, on the server, turns it into
//! RGB24 (protocol/README.md §2.3).
//!
//! The only Basar node that opens a device (AD-1). It does not talk to
//! libcamera itself: it runs the Pi's own capture tool (`libcamera-vid`, or
//! `rpicam-vid` on newer Raspberry Pi OS) asking for raw I420 on stdout, and
//! turns each frame into the contract's RGB24 (AD-3). The Pi's camera stack
//! — sensor tuning, exposure, white balance — stays the Pi's, and nothing
//! extra is installed (picamera2 is not on pi-bot, and would cost a Python
//! node's 100 MB to run always).
//!
//! **Time** (AD-5): `captured_ns` is CLOCK_REALTIME when the frame's last
//! byte was read — later than the sensor's exposure by the ISP and pipe
//! (about a frame). Measured against the sensor's own timestamps
//! (`--save-pts`) is a step 6 job; until then, events are a frame late at
//! worst, and consistently so.
//!
//! **Newest frame wins** here too: a reader thread takes frames off the pipe
//! as fast as the camera makes them and puts each in a one-frame slot. If
//! the loop that converts and sends is busy, the frame in the slot is
//! replaced, and the gap shows in `seq` (AD-4). The pipe is always drained,
//! so the camera tool never stalls on a full pipe.

use std::io::{BufReader, Read};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use basar::camera::Camera;
use basar::event::Event;
use basar::frame::Frame;
use basar::health::{clock_ns, Stats};
use basar::jpeg;
use basar::node::{self, Events};
use basar::yuv;
use dora_node_api::{dora_core::config::DataId, DoraNode, Event as Dora, TryRecvError};

const HEALTH_EVERY: Duration = Duration::from_secs(2);
const USAGE: &str = "basar-camera-libcamera --camera <camera.json> [--fps 15] \
[--command libcamera-vid] [--encoding rgb8|jpeg] [--quality 80] [--extra <args>]";

/// What goes on the `frame` output.
#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    /// The contract's RGB24, converted here from I420: camera and analysers
    /// on one machine.
    Rgb8,
    /// The tool's MJPEG at this quality, passed through: analysers elsewhere.
    Jpeg(u8),
}

struct Args {
    camera: String,
    fps: u32,
    command: Option<String>,
    encoding: Encoding,
    /// Passed to the capture tool as they are: camera-specific settings
    /// (autofocus, exposure) belong to the camera, so to the dataflow that
    /// names the camera, not to this node's code.
    extra: Vec<String>,
}

/// A raw frame off the pipe: seq, captured_ns, I420 or JPEG bytes.
type Raw = (u64, u64, Vec<u8>);

/// One frame, the newest; `None` in `ended` once the pipe has closed.
#[derive(Default)]
struct Slot {
    state: Mutex<(Option<Raw>, bool)>,
    filled: Condvar,
}

enum Take {
    Frame(Raw),
    Timeout,
    Ended,
}

impl Slot {
    fn put(&self, raw: Raw) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.0 = Some(raw); // replaces a frame nobody took: that is the drop
        self.filled.notify_one();
    }

    fn end(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.1 = true;
        self.filled.notify_one();
    }

    fn take(&self, timeout: Duration) -> Take {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (mut s, _) = self
            .filled
            .wait_timeout_while(s, timeout, |s| s.0.is_none() && !s.1)
            .unwrap_or_else(|e| e.into_inner());
        match s.0.take() {
            Some(raw) => Take::Frame(raw),
            None if s.1 => Take::Ended,
            None => Take::Timeout,
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("basar-camera-libcamera: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-camera-libcamera: not started by dora? {e}");
            return ExitCode::from(2);
        }
    };
    let mut events = Events::new(dora, "event");
    let camera = match Camera::load(&args.camera) {
        Ok(c) => c,
        Err(message) => {
            events.publish(&Event::Error { message });
            return ExitCode::from(2);
        }
    };
    events.source.camera = camera.id.clone();
    let (w, h) = (camera.width as usize, camera.height as usize);

    let mut child = match spawn(&args, w, h) {
        Ok(c) => c,
        Err(message) => {
            events.publish(&Event::Error { message });
            return ExitCode::from(2);
        }
    };
    let stdout = child.stdout.take().expect("piped");
    let slot = Arc::new(Slot::default());
    {
        let slot = Arc::clone(&slot);
        let encoding = args.encoding;
        std::thread::spawn(move || match encoding {
            Encoding::Rgb8 => read_frames(stdout, yuv::i420_len(w, h), &slot),
            Encoding::Jpeg(_) => read_jpegs(stdout, &slot),
        });
    }
    events.publish(&Event::Ready {
        resolution: [camera.width, camera.height],
    });
    eprintln!(
        "basar-camera-libcamera: {} {w}x{h} at {} fps, {}",
        camera.id,
        args.fps,
        match args.encoding {
            Encoding::Rgb8 => "rgb8".to_string(),
            Encoding::Jpeg(q) => format!("jpeg q{q}"),
        }
    );

    let output = DataId::from("frame".to_owned());
    let mut rgb = vec![0u8; w * h * 3];
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    let code = loop {
        match inputs.try_recv() {
            Ok(Dora::Stop(_)) | Err(TryRecvError::Closed) => break 0,
            _ => {}
        }
        match slot.take(Duration::from_millis(200)) {
            Take::Frame((seq, captured_ns, raw)) => {
                let sent = if args.encoding == Encoding::Rgb8 {
                    yuv::i420_to_rgb(&raw, w, h, &mut rgb);
                    let frame = Frame {
                        seq,
                        captured_ns,
                        width: camera.width,
                        height: camera.height,
                        pixels: &rgb,
                    };
                    node::send_frame(&mut events.node, &output, &frame)
                } else {
                    let meta = (camera.width, camera.height, seq, captured_ns);
                    node::send_encoded(&mut events.node, &output, basar::frame::JPEG, meta, raw)
                };
                if let Err(e) = sent {
                    eprintln!("basar-camera-libcamera: {e}");
                }
                stats.frame(seq);
            }
            Take::Timeout => {}
            Take::Ended => {
                let status = child.wait().map(|s| s.to_string()).unwrap_or_default();
                events.publish(&Event::Error {
                    message: format!("the camera stopped sending frames ({status})"),
                });
                break 1;
            }
        }
        if Instant::now() >= next_health {
            events.publish(&Event::Health(stats.report()));
            next_health += HEALTH_EVERY;
        }
    };

    let _ = child.kill();
    let _ = child.wait();
    if code == 0 {
        events.publish(&Event::Health(stats.report()));
        events.publish(&Event::Bye);
    }
    ExitCode::from(code)
}

/// Starts the capture tool: raw I420 or MJPEG on stdout, no preview, flushed
/// per frame.
fn spawn(args: &Args, w: usize, h: usize) -> Result<Child, String> {
    let codec: Vec<String> = match args.encoding {
        Encoding::Rgb8 => vec!["--codec".into(), "yuv420".into()],
        Encoding::Jpeg(q) => vec![
            "--codec".into(),
            "mjpeg".into(),
            "--quality".into(),
            q.to_string(),
        ],
    };
    let candidates = match &args.command {
        Some(c) => vec![c.clone()],
        None => vec!["rpicam-vid".into(), "libcamera-vid".into()],
    };
    let mut last = String::new();
    for cmd in candidates {
        let spawned = Command::new(&cmd)
            .args(["-t", "0", "-n", "--flush", "-o", "-"])
            .args(&codec)
            .args(["--width", &w.to_string(), "--height", &h.to_string()])
            .args(["--framerate", &args.fps.to_string()])
            .args(&args.extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn();
        match spawned {
            Ok(child) => return Ok(child),
            Err(e) => last = format!("{cmd}: {e}"),
        }
    }
    Err(format!("cannot start the camera: {last}"))
}

/// The reader thread: whole frames off the pipe, stamped as they complete,
/// each put in the slot over whatever was there.
fn read_frames(stdout: impl Read, len: usize, slot: &Slot) {
    let mut pipe = BufReader::with_capacity(len, stdout);
    for seq in 0u64.. {
        let mut buf = vec![0u8; len];
        if pipe.read_exact(&mut buf).is_err() {
            break; // the tool exited
        }
        slot.put((seq, clock_ns(), buf));
    }
    slot.end();
}

/// The reader thread for MJPEG: whole JPEGs off the pipe, found by their own
/// structure (`jpeg::next_jpeg`), stamped as they complete.
fn read_jpegs(stdout: impl Read, slot: &Slot) {
    let mut pipe = BufReader::with_capacity(256 * 1024, stdout);
    for seq in 0u64.. {
        match jpeg::next_jpeg(&mut pipe) {
            Ok(Some(buf)) => slot.put((seq, clock_ns(), buf)),
            Ok(None) => break, // the tool exited
            Err(e) => {
                eprintln!("basar-camera-libcamera: the MJPEG stream broke: {e}");
                break;
            }
        }
    }
    slot.end();
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut camera, mut fps, mut command, mut extra) = (None, 15, None, Vec::new());
    let (mut jpeg, mut quality) = (false, 80u8);
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--camera" => camera = Some(value()?),
            "--fps" => fps = value()?.parse().map_err(|_| "--fps must be a number")?,
            "--command" => command = Some(value()?),
            "--encoding" => {
                jpeg = match value()?.as_str() {
                    "rgb8" => false,
                    "jpeg" => true,
                    other => return Err(format!("--encoding is rgb8 or jpeg, not {other}")),
                }
            }
            "--quality" => {
                quality = value()?
                    .parse()
                    .ok()
                    .filter(|q| (1..=100).contains(q))
                    .ok_or("--quality is 1 to 100")?
            }
            "--extra" => extra = value()?.split_whitespace().map(String::from).collect(),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(Args {
        camera: camera.ok_or("--camera is required")?,
        fps,
        command,
        encoding: if jpeg {
            Encoding::Jpeg(quality)
        } else {
            Encoding::Rgb8
        },
        extra,
    })
}
