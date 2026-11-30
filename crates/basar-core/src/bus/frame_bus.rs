//! The frame bus: one slot holding the newest frame, and a cursor per reader.
//!
//! This is where vision is the opposite of Raneen's audio bus (AD-4). Audio
//! must never lose a sample, so Raneen's bus is a ring every reader walks in
//! order. A robot reacting to where things *were* is worse than one that
//! skipped a frame, so here a reader asks for "the newest frame I have not
//! seen" and is told how many it skipped to get there. Nothing queues, so a
//! slow analyser costs frames, never latency.
//!
//! Frames are shared as `Arc<Frame>`: publishing never copies pixels, and a
//! reader holding an old frame keeps it alive without blocking the writer.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::frame::Frame;

pub struct FrameBus {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    newest: Option<Arc<Frame>>,
    /// +1 per published frame. Cursors compare against this, not `seq`: the
    /// shell's numbering has gaps and is not ours to trust for ordering.
    generation: u64,
    closed: bool,
}

/// What a reader gets back from [`Cursor::next`].
#[allow(dead_code)] // the motion analyser (step 3) is the first reader
pub enum Next {
    /// The newest frame, and how many published frames this reader skipped.
    Frame(Arc<Frame>, u64),
    Timeout,
    /// The writer is gone; no frame will come again.
    Closed,
}

impl FrameBus {
    pub fn new() -> Arc<FrameBus> {
        Arc::new(FrameBus {
            state: Mutex::new(State {
                newest: None,
                generation: 0,
                closed: false,
            }),
            changed: Condvar::new(),
        })
    }

    /// Replaces the newest frame. Never blocks on readers.
    pub fn publish(&self, frame: Frame) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.newest = Some(Arc::new(frame));
        s.generation += 1;
        self.changed.notify_all();
    }

    pub fn close(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.closed = true;
        self.changed.notify_all();
    }

    /// A reader that starts with nothing seen: its first frame is whatever
    /// is newest when it first asks.
    #[allow(dead_code)] // the motion analyser (step 3) is the first reader
    pub fn cursor(self: &Arc<Self>) -> Cursor {
        Cursor {
            bus: Arc::clone(self),
            seen: 0,
        }
    }
}

pub struct Cursor {
    bus: Arc<FrameBus>,
    seen: u64,
}

impl Cursor {
    /// The newest frame this cursor has not seen, waiting up to `timeout`.
    #[allow(dead_code)] // the motion analyser (step 3) is the first reader
    pub fn next(&mut self, timeout: Duration) -> Next {
        let s = self.bus.state.lock().unwrap_or_else(|e| e.into_inner());
        let (s, _) = self
            .bus
            .changed
            .wait_timeout_while(s, timeout, |s| s.generation == self.seen && !s.closed)
            .unwrap_or_else(|e| e.into_inner());
        if s.generation > self.seen {
            let skipped = s.generation - self.seen - 1;
            self.seen = s.generation;
            let frame = s.newest.clone().expect("a generation always has a frame");
            Next::Frame(frame, skipped)
        } else if s.closed {
            Next::Closed
        } else {
            Next::Timeout
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u32) -> Frame {
        Frame {
            seq,
            captured_ns: seq as u64,
            width: 1,
            height: 1,
            stride: 3,
            pixels: vec![0; 3],
        }
    }

    const NOW: Duration = Duration::from_millis(0);

    #[test]
    fn a_slow_reader_gets_the_newest_frame_and_the_count_it_skipped() {
        let bus = FrameBus::new();
        let mut c = bus.cursor();
        for seq in 1..=3 {
            bus.publish(frame(seq));
        }
        match c.next(NOW) {
            Next::Frame(f, skipped) => assert_eq!((f.seq, skipped), (3, 2)),
            _ => panic!("expected a frame"),
        }
        assert!(matches!(c.next(NOW), Next::Timeout), "nothing new since");
    }

    #[test]
    fn readers_are_independent() {
        let bus = FrameBus::new();
        let (mut fast, mut slow) = (bus.cursor(), bus.cursor());
        bus.publish(frame(1));
        assert!(matches!(fast.next(NOW), Next::Frame(f, 0) if f.seq == 1));
        bus.publish(frame(2));
        assert!(matches!(fast.next(NOW), Next::Frame(f, 0) if f.seq == 2));
        assert!(matches!(slow.next(NOW), Next::Frame(f, 1) if f.seq == 2));
    }

    #[test]
    fn a_waiting_reader_wakes_on_publish_and_on_close() {
        let bus = FrameBus::new();
        let mut c = bus.cursor();
        let writer = {
            let bus = Arc::clone(&bus);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                bus.publish(frame(5));
                std::thread::sleep(Duration::from_millis(20));
                bus.close();
            })
        };
        let long = Duration::from_secs(5);
        assert!(matches!(c.next(long), Next::Frame(f, 0) if f.seq == 5));
        assert!(matches!(c.next(long), Next::Closed));
        writer.join().unwrap();
    }
}
