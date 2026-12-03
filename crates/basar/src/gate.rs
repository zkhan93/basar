//! When a model node should look (protocol/README.md §3.3).
//!
//! Face and object models cost a few hundred milliseconds a frame on a Pi.
//! The motion node already knows, for almost nothing, when the scene
//! changes — so the model nodes listen to it and look only when there is a
//! reason: motion in the last 2 s; once a second while they are following
//! something (a person sitting still makes no motion but is still there);
//! and every 5 s whatever happens, so nothing is missed for long. And never
//! more often than `max_fps`: a model node that took every frame it could
//! would hold a core flat out, and the Pi shares its cores with Raneen's
//! audio (measured: Raneen went from 66% to 78% of a core with both model
//! nodes uncapped, 2026-12-01).

use std::time::{Duration, Instant};

const AFTER_MOTION: Duration = Duration::from_secs(2);
const WHILE_TRACKING: Duration = Duration::from_secs(1);
const AT_LEAST: Duration = Duration::from_secs(5);

pub struct Gate {
    /// Without a motion input there is nothing to gate on: always look.
    enabled: bool,
    /// The shortest time between two looks, from `--max-fps`.
    min_interval: Duration,
    last_motion: Option<Instant>,
    last_look: Option<Instant>,
    /// Look at every frame (up to `max_fps`) while something is followed,
    /// not once a second: hands, whose gestures need every frame, and which
    /// can hold still in a pose without making motion.
    follow: bool,
}

impl Gate {
    pub fn new(enabled: bool, max_fps: f64) -> Gate {
        Gate {
            enabled,
            min_interval: if max_fps > 0.0 {
                Duration::from_secs_f64(1.0 / max_fps)
            } else {
                Duration::ZERO
            },
            last_motion: None,
            last_look: None,
            follow: false,
        }
    }

    /// See [`Gate::follow`]'s field: every frame while tracking.
    pub fn following(mut self, follow: bool) -> Gate {
        self.follow = follow;
        self
    }

    pub fn motion(&mut self, now: Instant) {
        self.last_motion = Some(now);
    }

    /// Whether to analyse a frame arriving `now`; `tracking` is whether any
    /// track is live. Records the look when the answer is yes.
    pub fn look(&mut self, now: Instant, tracking: bool) -> bool {
        let since = |t: Option<Instant>| t.map(|t| now.saturating_duration_since(t));
        if since(self.last_look).is_some_and(|d| d < self.min_interval) {
            return false;
        }
        let yes = !self.enabled
            || self.last_look.is_none()
            || since(self.last_motion).is_some_and(|d| d < AFTER_MOTION)
            || (tracking && self.follow)
            || (tracking && since(self.last_look).is_some_and(|d| d >= WHILE_TRACKING))
            || since(self.last_look).is_some_and(|d| d >= AT_LEAST);
        if yes {
            self.last_look = Some(now);
        }
        yes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, s: f64) -> Instant {
        t0 + Duration::from_secs_f64(s)
    }

    #[test]
    fn without_a_motion_input_it_always_looks() {
        let mut g = Gate::new(false, 0.0);
        let t0 = Instant::now();
        assert!((0..5).all(|i| g.look(at(t0, i as f64 * 0.01), false)));
    }

    #[test]
    fn max_fps_caps_looks_even_with_motion() {
        let mut g = Gate::new(true, 2.0);
        let t0 = Instant::now();
        g.motion(t0);
        assert!(g.look(t0, false));
        assert!(!g.look(at(t0, 0.3), false));
        assert!(g.look(at(t0, 0.5), false));
    }

    #[test]
    fn a_still_empty_room_is_looked_at_every_five_seconds() {
        let mut g = Gate::new(true, 0.0);
        let t0 = Instant::now();
        assert!(g.look(t0, false), "the first frame, to start");
        assert!(!g.look(at(t0, 1.0), false));
        assert!(!g.look(at(t0, 4.9), false));
        assert!(g.look(at(t0, 5.0), false));
    }

    #[test]
    fn motion_opens_it_for_two_seconds() {
        let mut g = Gate::new(true, 0.0);
        let t0 = Instant::now();
        g.look(t0, false);
        g.motion(at(t0, 1.0));
        assert!(g.look(at(t0, 1.1), false));
        assert!(g.look(at(t0, 2.9), false));
        assert!(!g.look(at(t0, 3.2), false));
    }

    #[test]
    fn something_followed_is_looked_at_once_a_second() {
        let mut g = Gate::new(true, 0.0);
        let t0 = Instant::now();
        g.look(t0, true);
        assert!(!g.look(at(t0, 0.5), true));
        assert!(g.look(at(t0, 1.0), true));
    }

    #[test]
    fn following_looks_at_every_frame_while_tracking_up_to_the_cap() {
        let t0 = Instant::now();
        let mut g = Gate::new(true, 10.0).following(true);
        assert!(g.look(t0, false), "the first look");
        assert!(!g.look(at(t0, 0.05), true), "capped at 10 a second");
        assert!(
            g.look(at(t0, 0.1), true),
            "tracking: no need to wait a second"
        );
        assert!(
            !g.look(at(t0, 0.3), false),
            "nothing followed: back to the gate"
        );
    }
}
