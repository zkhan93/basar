//! The counters behind `health` (protocol/README.md §4.2).
//!
//! Written by the ingest thread (and, from step 3, by analysers), read by
//! the session loop every two seconds. Atomics, because the writers are on
//! the hot path and must not take a lock per frame.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::protocol::Health;

#[derive(Default)]
pub struct Stats {
    frames_received: AtomicU64,
    seq_gaps: AtomicU64,
    /// The last `seq` seen, +1 (0 = none yet), to count gaps between frames.
    next_seq: AtomicU64,
}

impl Stats {
    /// One frame read in full. A jump in `seq` is frames the shell dropped.
    pub fn frame(&self, seq: u32) {
        self.frames_received.fetch_add(1, Ordering::Relaxed);
        let seq = seq as u64;
        let expected = self.next_seq.swap(seq + 1, Ordering::Relaxed);
        // 0 means no frame yet. A seq that went backwards is a shell
        // restart, not a gap.
        if expected != 0 && seq > expected {
            self.seq_gaps.fetch_add(seq - expected, Ordering::Relaxed);
        }
    }

    pub fn report(&self) -> Health {
        Health {
            frames_received: self.frames_received.load(Ordering::Relaxed),
            frames_analysed: BTreeMap::new(),
            seq_gaps: self.seq_gaps.load(Ordering::Relaxed),
            latency_ms: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_in_seq_are_counted() {
        let s = Stats::default();
        for seq in [0, 1, 2, 4, 5, 9] {
            s.frame(seq);
        }
        let h = s.report();
        assert_eq!((h.frames_received, h.seq_gaps), (6, 4)); // 3, 6, 7, 8
    }

    #[test]
    fn the_first_frame_need_not_be_zero_and_a_restart_is_no_gap() {
        let s = Stats::default();
        for seq in [100, 101, 0, 1] {
            s.frame(seq);
        }
        assert_eq!(s.report().seq_gaps, 0);
    }
}
