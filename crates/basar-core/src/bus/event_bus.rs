//! The event bus: every event, encoded once, to every sink, in order.
//!
//! A sink is somewhere events go — stdout (the shell reads it), ZeroMQ
//! (anyone on the network can). Each has its own thread and channel, so a
//! stalled reader of one cannot hold up the other, and publishing from any
//! thread never waits on I/O. Order is kept per sink: FIFO from one channel.

use std::io::Write;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::protocol::Event;

pub trait Sink: Send {
    fn write(&mut self, line: &str);
}

/// A sink's thread, and the channel that feeds it.
type SinkThread = (Sender<Arc<str>>, JoinHandle<()>);

pub struct EventBus {
    camera: String,
    sinks: Mutex<Vec<SinkThread>>,
}

impl EventBus {
    pub fn new(camera: &str, sinks: Vec<Box<dyn Sink>>) -> EventBus {
        let sinks = sinks
            .into_iter()
            .map(|mut sink| {
                let (tx, rx) = mpsc::channel::<Arc<str>>();
                let thread = std::thread::spawn(move || {
                    for line in rx {
                        sink.write(&line);
                    }
                });
                (tx, thread)
            })
            .collect();
        EventBus {
            camera: camera.to_string(),
            sinks: Mutex::new(sinks),
        }
    }

    /// Encodes once (with the envelope, §4.1) and hands the line to every sink.
    pub fn publish(&self, event: Event) {
        let line: Arc<str> = event.encode(&self.camera).into();
        for (tx, _) in self.sinks.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            let _ = tx.send(Arc::clone(&line));
        }
    }

    /// Delivers everything already published, then stops the sink threads.
    /// The last line a sink writes is the last event published before this.
    pub fn close(&self) {
        let sinks = std::mem::take(&mut *self.sinks.lock().unwrap_or_else(|e| e.into_inner()));
        for (tx, thread) in sinks {
            drop(tx);
            let _ = thread.join();
        }
    }
}

/// Stdout is protocol (rule 4 in CLAUDE.md): one JSON object per line, flushed
/// at once so the shell sees an event when it happens, not when a buffer fills.
pub struct Stdout;

impl Sink for Stdout {
    fn write(&mut self, line: &str) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

/// The ZeroMQ PUB socket (§4.4): topic `event`, then the same JSON as stdout.
pub struct Zmq {
    socket: zmq::Socket,
    _context: zmq::Context,
    warned: bool,
}

impl Zmq {
    pub fn bind(endpoint: &str) -> Result<Zmq, String> {
        let context = zmq::Context::new();
        let socket = context
            .socket(zmq::PUB)
            .map_err(|e| format!("zmq socket: {e}"))?;
        socket
            .bind(endpoint)
            .map_err(|e| format!("zmq bind {endpoint}: {e}"))?;
        Ok(Zmq {
            socket,
            _context: context,
            warned: false,
        })
    }
}

impl Sink for Zmq {
    fn write(&mut self, line: &str) {
        // DONTWAIT: PUB drops for slow subscribers by design; it must never
        // block the core. Say so once on stderr rather than per event.
        let sent = self
            .socket
            .send("event", zmq::SNDMORE | zmq::DONTWAIT)
            .and_then(|_| self.socket.send(line, zmq::DONTWAIT));
        if let Err(e) = sent {
            if !self.warned {
                eprintln!("basar-core: zmq publish failed ({e}); further failures not reported");
                self.warned = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Collect(Arc<Mutex<Vec<String>>>);
    impl Sink for Collect {
        fn write(&mut self, line: &str) {
            self.0.lock().unwrap().push(line.to_string());
        }
    }

    #[test]
    fn every_sink_gets_every_event_in_order_and_close_flushes() {
        let (a, b) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let bus = EventBus::new(
            "cam",
            vec![Box::new(Collect(a.clone())), Box::new(Collect(b.clone()))],
        );
        bus.publish(Event::Pong);
        bus.publish(Event::Bye);
        bus.close();
        for got in [a, b] {
            let got = got.lock().unwrap();
            assert_eq!(got.len(), 2);
            assert!(got[0].contains(r#""type":"pong""#) && got[1].contains(r#""type":"bye""#));
            assert!(got[0].contains(r#""camera":"cam""#));
        }
    }
}
