//! From detections in single frames to tracks that last (AD-7).
//!
//! A detector says "a face here, in this frame". A robot needs "face 3
//! appeared at 20° left, moved, and is gone": one stable id per thing, no
//! flicker from a single missed frame, and no news every frame for something
//! sitting still. This turns the first into the second, the same way for
//! faces and for objects:
//!
//! - **matching**: each detection goes to the live track of the same label
//!   it overlaps most (IoU ≥ 0.3), greedily, best overlap first;
//! - **settling**: a track is announced (`Appeared`) only once seen 3 times —
//!   one-frame false positives never reach the robot;
//! - **reporting**: a settled track is re-announced (`Moved`) only when it
//!   has really moved — its bearing changed by 2° or more since it was last
//!   reported — with its velocity in degrees a second. Something still says
//!   nothing between `Appeared` and `Disappeared` (an earlier version sent a
//!   heartbeat every 2 s, which made "moved" mean "still here" too);
//! - **losing**: a settled track is `Disappeared` after 3 analyses in a row
//!   without it *and* 1.5 s; an unsettled one is dropped silently.
//!
//! Pure: time is a number of seconds the caller passes in, so it is tested
//! without clocks or models.

/// One detection in one frame, in pixels.
#[derive(Debug, Clone)]
pub struct Detection {
    pub bbox: [f64; 4],
    pub score: f32,
    pub label: String,
    /// The track this detection is known to continue, when the detector
    /// knows better than box overlap: the hands node looks for each hand
    /// where the last frame's landmarks put it, so the hand it finds there
    /// *is* that track, however far it moved. Matched before any overlap;
    /// ignored if the track is gone or has another label. `None`: match by
    /// overlap (faces, objects, and hands found afresh by the palm detector).
    pub follows: Option<u64>,
}

/// What a tracker update says happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A track became real; the index is the detection it matched.
    Appeared { track: u64, detection: usize },
    /// A real track is worth reporting again.
    /// …with its velocity, (azimuth, elevation) degrees a second, smoothed.
    Moved {
        track: u64,
        detection: usize,
        velocity: (f64, f64),
    },
    /// A real track is gone; where it was last, and for how long it lived.
    Disappeared {
        track: u64,
        label: String,
        bbox: [f64; 4],
        seen_s: f64,
    },
}

const MATCH_IOU: f64 = 0.3;
const SETTLE_HITS: u32 = 3;
const REPORT_DEG: f64 = 2.0;
/// Weight of the newest sighting in the smoothed velocity: half, so one
/// jittery box does not read as a sprint.
const VELOCITY_SMOOTHING: f64 = 0.5;
const LOST_MISSES: u32 = 3;
const LOST_S: f64 = 1.5;
const UNSETTLED_MISSES: u32 = 2;

#[derive(Debug, Clone)]
struct Track {
    id: u64,
    label: String,
    bbox: [f64; 4],
    hits: u32,
    misses: u32,
    settled: bool,
    first_seen: f64,
    last_seen: f64,
    reported_bearing: (f64, f64),
    /// Bearing at the last sighting, and the smoothed velocity since.
    seen_bearing: (f64, f64),
    velocity: (f64, f64),
}

#[derive(Default)]
pub struct Tracker {
    next_id: u64,
    tracks: Vec<Track>,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker {
            next_id: 1,
            tracks: Vec::new(),
        }
    }

    /// Settled tracks that are alive now.
    pub fn live(&self) -> usize {
        self.tracks.iter().filter(|t| t.settled).count()
    }

    /// The ids of the settled tracks alive now, in order — what a node puts
    /// in its `health`, so consumers can drop tracks whose `disappeared` they
    /// never got (protocol/README.md §3.2).
    pub fn live_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .tracks
            .iter()
            .filter(|t| t.settled)
            .map(|t| t.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// One analysed frame's detections at time `t` (seconds). `bearing` turns
    /// a box into (azimuth, elevation). Returns the track each detection
    /// belongs to, and what changed.
    pub fn update(
        &mut self,
        detections: &[Detection],
        t: f64,
        bearing: impl Fn(&[f64; 4]) -> (f64, f64),
    ) -> (Vec<u64>, Vec<Change>) {
        // Every (track, detection) pair of the same label that overlaps
        // enough, best first; each side used once. A detection that says
        // which track it follows pairs with it first, whatever the overlap.
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for (ti, track) in self.tracks.iter().enumerate() {
            for (di, d) in detections.iter().enumerate() {
                if d.label == track.label && d.follows == Some(track.id) {
                    pairs.push((f64::INFINITY, ti, di));
                } else if d.label == track.label {
                    let overlap = iou(&track.bbox, &d.bbox);
                    if overlap >= MATCH_IOU {
                        pairs.push((overlap, ti, di));
                    }
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut track_of = vec![0u64; detections.len()];
        let (mut used_t, mut used_d) = (
            vec![false; self.tracks.len()],
            vec![false; detections.len()],
        );
        let mut changes = Vec::new();
        for (_, ti, di) in pairs {
            if used_t[ti] || used_d[di] {
                continue;
            }
            used_t[ti] = true;
            used_d[di] = true;
            let track = &mut self.tracks[ti];
            let now = bearing(&detections[di].bbox);
            let dt = t - track.last_seen;
            if dt > 0.0 {
                let k = VELOCITY_SMOOTHING;
                let inst = (
                    (now.0 - track.seen_bearing.0) / dt,
                    (now.1 - track.seen_bearing.1) / dt,
                );
                track.velocity = (
                    k * inst.0 + (1.0 - k) * track.velocity.0,
                    k * inst.1 + (1.0 - k) * track.velocity.1,
                );
            }
            track.bbox = detections[di].bbox;
            track.hits += 1;
            track.misses = 0;
            track.last_seen = t;
            track.seen_bearing = now;
            track_of[di] = track.id;
            if !track.settled && track.hits >= SETTLE_HITS {
                track.settled = true;
                track.reported_bearing = now;
                changes.push(Change::Appeared {
                    track: track.id,
                    detection: di,
                });
            } else if track.settled {
                let (a0, e0) = track.reported_bearing;
                if (now.0 - a0).abs().max((now.1 - e0).abs()) >= REPORT_DEG {
                    track.reported_bearing = now;
                    changes.push(Change::Moved {
                        track: track.id,
                        detection: di,
                        velocity: track.velocity,
                    });
                }
            }
        }
        // Tracks nobody matched this time.
        for (ti, track) in self.tracks.iter_mut().enumerate() {
            if !used_t[ti] {
                track.misses += 1;
            }
        }
        self.tracks.retain(|track| {
            let lost = if track.settled {
                track.misses >= LOST_MISSES && t - track.last_seen >= LOST_S
            } else {
                track.misses >= UNSETTLED_MISSES
            };
            if lost && track.settled {
                changes.push(Change::Disappeared {
                    track: track.id,
                    label: track.label.clone(),
                    bbox: track.bbox,
                    seen_s: track.last_seen - track.first_seen,
                });
            }
            !lost
        });
        // Detections nobody matched start new tracks.
        for (di, d) in detections.iter().enumerate() {
            if !used_d[di] {
                let id = self.next_id;
                self.next_id += 1;
                track_of[di] = id;
                self.tracks.push(Track {
                    id,
                    label: d.label.clone(),
                    bbox: d.bbox,
                    hits: 1,
                    misses: 0,
                    settled: false,
                    first_seen: t,
                    last_seen: t,
                    reported_bearing: bearing(&d.bbox),
                    seen_bearing: bearing(&d.bbox),
                    velocity: (0.0, 0.0),
                });
            }
        }
        (track_of, changes)
    }
}

/// Intersection over union of two boxes `[x0, y0, x1, y1]`.
pub fn iou(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = w * h;
    let area = |r: &[f64; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let union = area(a) + area(b) - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn det(x: f64) -> Detection {
        Detection {
            bbox: [x, 10.0, x + 40.0, 50.0],
            score: 0.9,
            label: "face".into(),
            follows: None,
        }
    }

    /// Bearing = x of the box's left edge, in "degrees", to make moves easy.
    fn by_x(b: &[f64; 4]) -> (f64, f64) {
        (b[0], 0.0)
    }

    #[test]
    fn a_track_appears_only_after_three_sightings() {
        let mut t = Tracker::new();
        assert!(t.update(&[det(0.0)], 0.0, by_x).1.is_empty());
        assert!(t.update(&[det(1.0)], 0.2, by_x).1.is_empty());
        let (ids, changes) = t.update(&[det(1.0)], 0.4, by_x);
        assert_eq!(
            changes,
            vec![Change::Appeared {
                track: ids[0],
                detection: 0
            }]
        );
        assert_eq!(t.live(), 1);
    }

    #[test]
    fn a_one_frame_ghost_never_appears_or_disappears() {
        let mut t = Tracker::new();
        t.update(&[det(0.0)], 0.0, by_x);
        for i in 1..6 {
            assert!(t.update(&[], i as f64, by_x).1.is_empty());
        }
        assert_eq!(t.live(), 0);
    }

    #[test]
    fn moved_only_when_it_really_moves_and_never_as_a_heartbeat() {
        let mut t = Tracker::new();
        for i in 0..3 {
            t.update(&[det(0.0)], i as f64 * 0.1, by_x);
        }
        // 1° is not a move; 3° is.
        assert!(t.update(&[det(1.0)], 0.4, by_x).1.is_empty());
        assert!(matches!(
            t.update(&[det(3.0)], 0.5, by_x).1[..],
            [Change::Moved { .. }]
        ));
        // Still for ten seconds: nothing to say.
        for i in 1..=10 {
            assert!(t.update(&[det(3.0)], 0.5 + i as f64, by_x).1.is_empty());
        }
    }

    #[test]
    fn velocity_is_degrees_a_second_and_its_sign_is_the_direction() {
        let mut t = Tracker::new();
        // Moving +10°/s (to the left, in the robot's frame), 0.1 s apart.
        let mut moves = Vec::new();
        for i in 0..8 {
            moves.extend(t.update(&[det(i as f64)], i as f64 * 0.1, by_x).1);
        }
        // Reported every 2°; the last report's velocity has settled near 10.
        match moves
            .iter()
            .rev()
            .find(|c| matches!(c, Change::Moved { .. }))
        {
            Some(Change::Moved { velocity, .. }) => {
                assert!((velocity.0 - 10.0).abs() < 1.0, "{velocity:?}");
                assert!(velocity.1.abs() < 1e-9);
            }
            other => panic!("expected a move, got {other:?}"),
        }
    }

    #[test]
    fn disappeared_needs_three_misses_and_a_second_and_a_half() {
        let mut t = Tracker::new();
        for i in 0..3 {
            t.update(&[det(0.0)], i as f64 * 0.1, by_x);
        }
        // Three quick misses are not enough time.
        for i in 0..3 {
            assert!(t.update(&[], 0.3 + i as f64 * 0.1, by_x).1.is_empty());
        }
        let (_, changes) = t.update(&[], 2.0, by_x);
        assert!(
            matches!(&changes[..], [Change::Disappeared { label, seen_s, .. }] if label == "face" && (*seen_s - 0.2).abs() < 1e-9)
        );
        assert_eq!(t.live(), 0);
    }

    #[test]
    fn two_things_keep_their_own_ids_and_labels_never_mix() {
        let mut t = Tracker::new();
        let cup = Detection {
            label: "cup".into(),
            ..det(0.0)
        };
        let (first, _) = t.update(&[det(0.0), det(200.0), cup.clone()], 0.0, by_x);
        let (again, _) = t.update(&[det(201.0), cup, det(1.0)], 0.1, by_x);
        assert_eq!(
            (again[0], again[1], again[2]),
            (first[1], first[2], first[0])
        );
    }

    #[test]
    fn live_ids_are_the_settled_tracks_only() {
        let mut t = Tracker::new();
        for i in 0..3 {
            t.update(&[det(0.0)], i as f64 * 0.1, by_x);
        }
        t.update(&[det(0.0), det(300.0)], 0.3, by_x); // a second, unsettled
        assert_eq!(t.live_ids(), vec![1]);
    }

    #[test]
    fn iou_of_boxes() {
        let a = [0.0, 0.0, 10.0, 10.0];
        assert_eq!(iou(&a, &a), 1.0);
        assert_eq!(iou(&a, &[20.0, 20.0, 30.0, 30.0]), 0.0);
        assert!((iou(&a, &[5.0, 0.0, 15.0, 10.0]) - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_detection_that_says_which_track_it_follows_keeps_that_id_however_far_it_moved() {
        let mut t = Tracker::new();
        let (first, _) = t.update(&[det(0.0)], 0.0, by_x);
        // 300 px in one frame: no overlap at all, so by overlap a new track…
        let (jumped, _) = t.update(&[det(300.0)], 0.1, by_x);
        assert_ne!(jumped[0], first[0]);
        // …but a detection that follows the track stays it.
        let mut t = Tracker::new();
        let (first, _) = t.update(&[det(0.0)], 0.0, by_x);
        let far = Detection {
            follows: Some(first[0]),
            ..det(300.0)
        };
        let (kept, _) = t.update(&[far], 0.1, by_x);
        assert_eq!(kept[0], first[0]);
        // A hint naming a track that does not exist is just ignored.
        let ghost = Detection {
            follows: Some(999),
            ..det(600.0)
        };
        let (new, _) = t.update(&[ghost], 0.2, by_x);
        assert_ne!(new[0], 999);
    }
}
