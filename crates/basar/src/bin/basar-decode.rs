//! `basar-decode` — JPEG frames in, the contract's RGB24 frames out.
//!
//! ```text
//! inputs:  frame   jpeg, from a camera node on another machine (queue_size: 1)
//! outputs: frame   rgb8, the same seq and captured_ns
//!          event   ready · health every 2 s · error · bye
//! args:    --camera <camera.json>
//! ```
//!
//! The other end of the camera node's `--encoding jpeg` (AD-15,
//! protocol/README.md §2.3). It runs on the server beside the analysers, so
//! the network carries ~40 KB a frame and each frame is decoded once, here,
//! not once per analyser. To every analyser it *is* the camera: they read
//! its `frame` output and never see a JPEG (AD-3).
//!
//! The newest frame wins on both sides: its own input is `queue_size: 1`,
//! so if decoding falls behind the camera, dora drops JPEGs before they are
//! decoded, and the gap shows in `seq` downstream as it would from the
//! camera itself (AD-4).

use std::process::ExitCode;
use std::time::{Duration, Instant};

use basar::camera::Camera;
use basar::event::Event;
use basar::frame::Frame;
use basar::health::Stats;
use basar::jpeg;
use basar::node::{self, Events};
use dora_node_api::{dora_core::config::DataId, DoraNode, Event as Dora};

const HEALTH_EVERY: Duration = Duration::from_secs(2);
const USAGE: &str =
    "basar-decode --camera <camera.json>  (run by dora; see protocol/README.md §2.3)";

fn main() -> ExitCode {
    let camera_path = match parse_args() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("basar-decode: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-decode: not started by dora? {e}");
            return ExitCode::from(2);
        }
    };
    let mut events = Events::new(dora, "event");
    let camera = match Camera::load(&camera_path) {
        Ok(c) => c,
        Err(message) => {
            events.publish(&Event::Error { message });
            return ExitCode::from(2);
        }
    };
    events.source.camera = camera.id.clone();
    events.publish(&Event::Ready {
        resolution: [camera.width, camera.height],
    });

    let (w, h) = (camera.width as usize, camera.height as usize);
    let output = DataId::from("frame".to_owned());
    let mut rgb = vec![0u8; w * h * 3];
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    loop {
        let wait = next_health.saturating_duration_since(Instant::now());
        match inputs.recv_timeout(wait) {
            None | Some(Dora::Stop(_)) => break,
            Some(Dora::Input { metadata, data, .. }) => {
                let decoded = node::header(&metadata.parameters)
                    .and_then(|hd| hd.check_jpeg(&camera))
                    .and_then(|ids| {
                        jpeg::decode(node::pixels(&data)?, w, h, &mut rgb)?;
                        Ok(ids)
                    });
                let (seq, captured_ns) = match decoded {
                    Ok(ids) => ids,
                    Err(message) => {
                        events.publish(&Event::Error { message });
                        return ExitCode::from(1);
                    }
                };
                stats.frame(seq);
                let frame = Frame {
                    seq,
                    captured_ns,
                    width: camera.width,
                    height: camera.height,
                    pixels: &rgb,
                };
                if let Err(e) = node::send_frame(&mut events.node, &output, &frame) {
                    eprintln!("basar-decode: {e}");
                }
                // Capture → decoded and sent: the network's share of every
                // analyser's latency, on the wall clock both hosts share.
                stats.latency(captured_ns);
            }
            Some(_) => {}
        }
        if Instant::now() >= next_health {
            events.publish(&Event::Health(stats.report()));
            next_health += HEALTH_EVERY;
        }
    }

    events.publish(&Event::Health(stats.report()));
    events.publish(&Event::Bye);
    ExitCode::SUCCESS
}

fn parse_args() -> Result<String, String> {
    let mut args = std::env::args().skip(1);
    let mut camera = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--camera" => camera = Some(args.next().ok_or("--camera needs a value")?),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    camera.ok_or_else(|| "--camera is required".into())
}
