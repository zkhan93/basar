//! The counters behind `health` (protocol/README.md §4.2).
//!
//! Written by the ingest thread and the analysers, read by the session loop
//! every two seconds. Ingest's counters are atomics: it is on the hot path
//! for every frame and must not take a lock. Analysers take a lock once per
//! *analysed* frame — a handful a second, never contended long enough to
//! matter, and it keeps one map instead of a field per analyser.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::protocol::Health;

#[derive(Default)]
pub struct Stats {
    frames_received: AtomicU64,
    seq_gaps: AtomicU64,
    /// The last `seq` seen, +1 (0 = none yet), to count gaps between frames.
    next_seq: AtomicU64,
    analysed: Mutex<BTreeMap<&'static str, u64>>,
    /// Capture → event, ms, since the last report.
    latencies: Mutex<Vec<f64>>,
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

    /// An analyser looked at one frame (whether or not it found anything).
    pub fn analysed(&self, analyser: &'static str) {
        *lock(&self.analysed).entry(analyser).or_default() += 1;
    }

    /// An event about the frame captured at `captured_ns` was just published.
    /// Measured on the shell's clock (AD-5): the shell and core share a host,
    /// so "now" on CLOCK_MONOTONIC is comparable with the capture stamp.
    pub fn latency(&self, captured_ns: u64) {
        let ms = monotonic_ns().saturating_sub(captured_ns) as f64 / 1e6;
        lock(&self.latencies).push(ms);
    }

    /// The `health` body. Counters are cumulative; latency covers the period
    /// since the previous report, so it is drained here.
    pub fn report(&self) -> Health {
        let mut lat = std::mem::take(&mut *lock(&self.latencies));
        lat.sort_by(f64::total_cmp);
        Health {
            frames_received: self.frames_received.load(Ordering::Relaxed),
            frames_analysed: lock(&self.analysed)
                .iter()
                .map(|(k, v)| (k.to_string(), *v))
                .collect(),
            seq_gaps: self.seq_gaps.load(Ordering::Relaxed),
            latency_ms: lat.last().map(|max| (lat[lat.len() / 2], *max)),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `CLOCK_MONOTONIC` in ns — the clock the shell stamps `captured_ns` with.
/// `std::time::Instant` reads the same clock on Linux but will not say its
/// value, so ask the kernel directly.
pub fn monotonic_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid, writable timespec; CLOCK_MONOTONIC always exists.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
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

    #[test]
    fn analysed_counts_per_analyser_and_latency_is_per_period() {
        let s = Stats::default();
        s.analysed("motion");
        s.analysed("motion");
        let now = monotonic_ns();
        s.latency(now - 5_000_000); // captured 5 ms ago
        let h = s.report();
        assert_eq!(h.frames_analysed["motion"], 2);
        let (p50, max) = h.latency_ms.expect("one latency");
        assert!((5.0..50.0).contains(&p50) && p50 == max, "{p50} {max}");
        assert_eq!(s.report().latency_ms, None, "drained by the report");
        assert_eq!(
            s.report().frames_analysed["motion"],
            2,
            "counts are cumulative"
        );
    }
}
