//! `basar-zmq-bridge` — Basar's events, off the dataflow and onto ZeroMQ.
//!
//! ```text
//! inputs:  any number of `event` outputs (motion/event, …)
//! args:    [--endpoint tcp://127.0.0.1:5560] [--upstream tcp://host:port]…
//!          [--topic basar.event] [--stdout]   (env BASAR_ZMQ_PUB)
//! ```
//!
//! Publishes each event on topic `basar.event`, byte for byte as the node
//! wrote it (protocol/README.md §4). It is how Raneen-style consumers — and
//! `tools/basar-watch.py` — hear Basar without being dora nodes. It adds
//! nothing and changes nothing.
//!
//! One socket, two ways in: it *binds* `--endpoint`, for tools on this
//! machine, and *connects* to each `--upstream` — the house broker's
//! publisher side (khancave `zmq-broker`, `tcp://192.168.1.71:5570`), where
//! every other consumer finds it without knowing which machine runs Basar
//! (the user's choice, 2026-12-05). A ZeroMQ socket may do both at once; a
//! broker that is down costs nothing — the connect retries in the
//! background and the local endpoint carries on. The topic was `event`;
//! on a shared broker other publishers say `event` too, so it is namespaced.

use std::process::ExitCode;

use dora_node_api::{DoraNode, Event as Dora};

const DEFAULT_ENDPOINT: &str = "tcp://127.0.0.1:5560";
const DEFAULT_TOPIC: &str = "basar.event";
const USAGE: &str = "basar-zmq-bridge [--endpoint <zmq endpoint>] [--upstream <endpoint>]... \
[--topic basar.event] [--stdout]  (run by dora)";

fn main() -> ExitCode {
    let mut endpoint = std::env::var("BASAR_ZMQ_PUB")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_ENDPOINT.into());
    let mut stdout = false;
    let mut upstream: Vec<String> = Vec::new();
    let mut topic = DEFAULT_TOPIC.to_string();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next()) {
            ("--endpoint", Some(value)) => endpoint = value,
            ("--upstream", Some(value)) => upstream.push(value),
            ("--topic", Some(value)) => topic = value,
            ("--stdout", next) => {
                stdout = true;
                if let Some(extra) = next {
                    eprintln!("basar-zmq-bridge: unexpected {extra}\n{USAGE}");
                    return ExitCode::from(2);
                }
            }
            _ => {
                eprintln!("basar-zmq-bridge: bad argument {flag}\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }

    // A PUB endpoint that cannot be bound is configuration the user asked
    // for, so it is fatal rather than silently skipped.
    let ctx = zmq::Context::new();
    let socket = match ctx
        .socket(zmq::PUB)
        .and_then(|s| s.bind(&endpoint).map(|_| s))
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("basar-zmq-bridge: cannot bind {endpoint}: {e}");
            return ExitCode::from(2);
        }
    };
    for up in &upstream {
        // Only a malformed address fails here; an unreachable broker does not.
        if let Err(e) = socket.connect(up) {
            eprintln!("basar-zmq-bridge: cannot connect to {up}: {e}");
            return ExitCode::from(2);
        }
    }
    let (_dora, mut inputs) = match DoraNode::init_from_env() {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("basar-zmq-bridge: not started by dora? {e}");
            return ExitCode::from(2);
        }
    };
    eprintln!("basar-zmq-bridge: publishing {topic:?} on {endpoint}, and to {upstream:?}");

    let mut warned = false;
    while let Some(event) = inputs.recv() {
        match event {
            Dora::Input { id, data, .. } => {
                let Ok(json) = <&str>::try_from(&data) else {
                    eprintln!("basar-zmq-bridge: input {id} is not one JSON string; ignored");
                    continue;
                };
                if stdout {
                    println!("{json}");
                }
                // DONTWAIT: a stalled subscriber must not stall the dataflow.
                if let Err(e) =
                    socket.send_multipart([topic.as_bytes(), json.as_bytes()], zmq::DONTWAIT)
                {
                    if !warned {
                        eprintln!(
                            "basar-zmq-bridge: send failed ({e}); dropping until it recovers"
                        );
                        warned = true;
                    }
                }
            }
            Dora::Stop(_) => break,
            _ => {}
        }
    }
    ExitCode::SUCCESS
}
