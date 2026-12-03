//! The counters behind `health` (protocol/README.md §3.2), one set per node.
//!
//! A node is one loop on one thread, so these are plain fields — the
//! atomics and locks of the hand-built core went with its threads (AD-11).

use crate::event::Health;

#[derive(Default)]
pub struct Stats {
    frames_received: u64,
    frames_skipped: u64,
    /// Counted only by analysers that look at some frames, not all.
    frames_analysed: Option<u64>,
    /// The last `seq` seen, to count gaps between frames.
    last_seq: Option<u64>,
    /// Capture → event, ms, since the last report.
    latencies: Vec<f64>,
}

impl Stats {
    /// One frame received. A jump in `seq` is frames dropped on the way —
    /// by the camera, or by dora while this node was busy (§2.2).
    pub fn frame(&mut self, seq: u64) {
        self.frames_received += 1;
        // A seq that went backwards is a camera restart, not a gap.
        if let Some(last) = self.last_seq.filter(|&last| seq > last + 1) {
            self.frames_skipped += seq - last - 1;
        }
        self.last_seq = Some(seq);
    }

    /// A gated analyser looked at a frame (see `gate.rs`).
    pub fn analysed(&mut self) {
        *self.frames_analysed.get_or_insert(0) += 1;
    }

    /// An event about the frame captured at `captured_ns` was just published.
    /// Both stamps are on the wall clock (AD-5): the camera may be on
    /// another host, and the wall clock is the one NTP keeps the same on
    /// both. A clock step can skew one reading; it never goes negative.
    pub fn latency(&mut self, captured_ns: u64) {
        let ms = clock_ns().saturating_sub(captured_ns) as f64 / 1e6;
        self.latencies.push(ms);
    }

    /// The `health` body. Counters are cumulative; latency covers the period
    /// since the previous report, so it is drained here.
    pub fn report(&mut self) -> Health {
        let mut lat = std::mem::take(&mut self.latencies);
        lat.sort_by(f64::total_cmp);
        Health {
            frames_received: self.frames_received,
            frames_skipped: self.frames_skipped,
            frames_analysed: self.frames_analysed,
            tracks: None,
            latency_ms: lat.last().map(|max| (lat[lat.len() / 2], *max)),
        }
    }
}

/// `CLOCK_REALTIME` in ns since the Unix epoch — the clock the camera stamps
/// `captured_ns` with (AD-5, amended for AD-15). Not `CLOCK_MONOTONIC`: that
/// counts from each host's boot, so a stamp from the Pi means nothing on the
/// server. Asked of the kernel directly, like before, so both ends read the
/// same clock the same way.
pub fn clock_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid, writable timespec; CLOCK_REALTIME always exists.
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_in_seq_are_counted() {
        let mut s = Stats::default();
        for seq in [0, 1, 2, 4, 5, 9] {
            s.frame(seq);
        }
        let h = s.report();
        assert_eq!((h.frames_received, h.frames_skipped), (6, 4)); // 3, 6, 7, 8
    }

    #[test]
    fn the_first_frame_need_not_be_zero_and_a_restart_is_no_gap() {
        let mut s = Stats::default();
        for seq in [100, 101, 0, 1] {
            s.frame(seq);
        }
        assert_eq!(s.report().frames_skipped, 0);
    }

    #[test]
    fn latency_is_per_period() {
        let mut s = Stats::default();
        s.latency(clock_ns() - 5_000_000); // captured 5 ms ago
        let (p50, max) = s.report().latency_ms.expect("one latency");
        assert!((5.0..50.0).contains(&p50) && p50 == max, "{p50} {max}");
        assert_eq!(s.report().latency_ms, None, "drained by the report");
    }
}
