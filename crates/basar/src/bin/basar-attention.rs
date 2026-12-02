//! `basar-attention` — motion that nothing known explains.
//!
//! ```text
//! inputs:  motion   (motion/event)
//!          <any>    (faces/event, objects/event: their tracks)
//! outputs: event    ready · unexplained_motion · health · error · bye
//! args:    --camera <camera.json>
//! ```
//!
//! Joins the motion node's regions with the tracks the faces and objects
//! nodes are following (protocol/README.md §3.4). Motion over a followed
//! thing is that thing moving — already on its track as `moved`. Motion over
//! nothing known is published once a second per place, with the edge of the
//! view it touches: the thing a robot should turn to look at.
//!
//! Its own node, not part of the motion node: motion already feeds faces
//! and objects (it tells them when to look), so motion listening to them
//! too would close a loop in the dataflow. This keeps the graph one way.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use basar::attention::Attention;
use basar::camera::Camera;
use basar::event::Event;
use basar::health::Stats;
use basar::node::Events;
use dora_node_api::{DoraNode, Event as Dora};

const HEALTH_EVERY: Duration = Duration::from_secs(2);
const USAGE: &str = "basar-attention --camera <camera.json>  (run by dora)";

fn main() -> ExitCode {
    let camera_path = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [flag, path] if flag == "--camera" => path.clone(),
        _ => {
            eprintln!("basar-attention: --camera is required\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-attention: not started by dora? {e}");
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

    let started = Instant::now();
    let mut attention = Attention::new();
    // frames_received counts motion events: this node's "frames" are what
    // motion saw.
    let mut stats = Stats::default();
    let mut next_health = Instant::now() + HEALTH_EVERY;
    loop {
        let wait = next_health.saturating_duration_since(Instant::now());
        match inputs.recv_timeout(wait) {
            None | Some(Dora::Stop(_)) => break,
            Some(Dora::Input { data, .. }) => {
                let Ok(text) = <&str>::try_from(&data) else {
                    continue;
                };
                let Ok(e) = serde_json::from_str::<serde_json::Value>(text) else {
                    continue;
                };
                if e["type"] == "motion" {
                    stats.analysed();
                    let out = attention.motion(started.elapsed().as_secs_f64(), &e);
                    for u in &out {
                        events.publish(u);
                        if let Event::Unexplained { captured_ns, .. } = u {
                            stats.latency(*captured_ns);
                        }
                    }
                } else if e["type"] == "health" {
                    attention.health(&e);
                } else {
                    attention.track_event(&e);
                }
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
