//! Tracker changes → events: boxes into 0–1 of the image, bearings from the
//! camera (the same for faces and objects).

use crate::camera::Camera;
use crate::event::{Event, Sighting};
use crate::track::{Change, Detection};

/// The box as 0–1 of the image, and its centre's bearing.
pub fn place(camera: &Camera, bbox: &[f64; 4]) -> ([f64; 4], f64, f64) {
    let (w, h) = (camera.width as f64, camera.height as f64);
    let (azimuth, elevation) = camera.bearing((bbox[0] + bbox[2]) / 2.0, (bbox[1] + bbox[3]) / 2.0);
    (
        [bbox[0] / w, bbox[1] / h, bbox[2] / w, bbox[3] / h],
        azimuth,
        elevation,
    )
}

pub fn events(
    camera: &Camera,
    captured_ns: u64,
    detections: &[Detection],
    changes: &[Change],
) -> Vec<Event> {
    changes
        .iter()
        .map(|change| match change {
            Change::Appeared { track, detection }
            | Change::Moved {
                track, detection, ..
            } => {
                let d = &detections[*detection];
                let velocity = match change {
                    Change::Moved { velocity, .. } => Some(*velocity),
                    _ => None,
                };
                let (bbox, azimuth, elevation) = place(camera, &d.bbox);
                let s = Sighting {
                    captured_ns,
                    track: *track,
                    label: d.label.clone(),
                    confidence: d.score,
                    bbox,
                    azimuth,
                    elevation,
                    velocity,
                };
                if matches!(change, Change::Appeared { .. }) {
                    Event::Appeared(s)
                } else {
                    Event::Moved(s)
                }
            }
            Change::Disappeared {
                track,
                label,
                bbox,
                seen_s,
            } => {
                let (bbox, azimuth, elevation) = place(camera, bbox);
                Event::Disappeared {
                    track: *track,
                    label: label.clone(),
                    bbox,
                    azimuth,
                    elevation,
                    seen_s: *seen_s,
                }
            }
        })
        .collect()
}
