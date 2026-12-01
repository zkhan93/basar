//! The camera, as data (AD-6): `camera.json`, and pixel → bearing (AD-9).
//!
//! No node asks the camera what it is. The dataflow hands every node that
//! needs it this file (`--camera`), and everything Basar says about *where*
//! something is comes from it.
//! The maths is protocol/README.md §5.2; `protocol/bearing.py` is the
//! reference, and the tests below pin the same cases it pins.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    pub id: String,
    pub width: u16,
    pub height: u16,
    fx: f64,
    fy: f64,
    cx: f64,
    cy: f64,
    /// The mount as one rotation, `Rz(yaw) · Ry(pitch) · Rx(roll)`, computed
    /// once: every bearing applies the same matrix.
    mount: [[f64; 3]; 3],
}

impl Camera {
    /// Reads and parses a camera file, naming the file in any error.
    pub fn load(path: &str) -> Result<Camera, String> {
        std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| Camera::from_json(&text))
            .map_err(|e| format!("camera file {path}: {e}"))
    }

    pub fn from_json(text: &str) -> Result<Camera, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
        let id = v["id"].as_str().ok_or("`id` must be a string")?.to_string();
        let res = v["resolution"]
            .as_array()
            .filter(|r| r.len() == 2)
            .ok_or("`resolution` must be [width, height]")?;
        let dim = |i: usize, name: &str| -> Result<u16, String> {
            res[i]
                .as_u64()
                .filter(|&n| n > 0 && n <= u16::MAX as u64)
                .map(|n| n as u16)
                .ok_or(format!("`resolution` {name} must be 1–65535"))
        };
        let (width, height) = (dim(0, "width")?, dim(1, "height")?);

        let k = &v["intrinsics"];
        let num = |key: &str| -> Result<f64, String> {
            k[key]
                .as_f64()
                .ok_or(format!("`intrinsics.{key}` must be a number"))
        };
        let (fx, fy, cx, cy) = (num("fx")?, num("fy")?, num("cx")?, num("cy")?);
        if fx <= 0.0 || fy <= 0.0 {
            return Err("`intrinsics.fx` and `fy` must be positive".into());
        }

        // Mount angles are optional: a camera not yet on the robot has none,
        // and its bearings are then relative to its own optical axis.
        let angle = |key: &str| v["mount"][key].as_f64().unwrap_or(0.0).to_radians();
        let mount = rotation(angle("yaw_deg"), angle("pitch_deg"), angle("roll_deg"));

        Ok(Camera {
            id,
            width,
            height,
            fx,
            fy,
            cx,
            cy,
            mount,
        })
    }

    /// (azimuth, elevation) in degrees of continuous pixel `(u, v)` (§5.1),
    /// in the robot's frame: azimuth positive to the left, elevation up.
    pub fn bearing(&self, u: f64, v: f64) -> (f64, f64) {
        // The ray in the camera's frame: x forward, y left, z up — so right
        // of centre is −y and below centre is −z.
        let ray = [1.0, -(u - self.cx) / self.fx, -(v - self.cy) / self.fy];
        let m = &self.mount;
        let d: [f64; 3] = std::array::from_fn(|i| (0..3).map(|j| m[i][j] * ray[j]).sum());
        let mut azimuth = d[1].atan2(d[0]).to_degrees();
        if azimuth <= -180.0 {
            azimuth += 360.0;
        }
        let elevation = d[2].atan2(d[0].hypot(d[1])).to_degrees();
        (azimuth, elevation)
    }
}

/// `Rz(yaw) · Ry(pitch) · Rx(roll)`, right-hand rule about each axis:
/// positive yaw turns left, positive pitch tilts down, positive roll drops
/// the right side (protocol/README.md §5.2).
fn rotation(yaw: f64, pitch: f64, roll: f64) -> [[f64; 3]; 3] {
    let (sr, cr) = roll.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cr, -sr], [0.0, sr, cr]];
    let ry = [[cp, 0.0, sp], [0.0, 1.0, 0.0], [-sp, 0.0, cp]];
    let rz = [[cy, -sy, 0.0], [sy, cy, 0.0], [0.0, 0.0, 1.0]];
    mul(&rz, &mul(&ry, &rx))
}

fn mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FX: f64 = 600.0;

    fn cam(yaw: f64, pitch: f64, roll: f64) -> Camera {
        Camera::from_json(&format!(
            r#"{{"id": "t", "resolution": [640, 480],
                "intrinsics": {{"fx": {FX}, "fy": {FX}, "cx": 320, "cy": 240}},
                "mount": {{"yaw_deg": {yaw}, "pitch_deg": {pitch}, "roll_deg": {roll}}}}}"#
        ))
        .unwrap()
    }

    fn close(got: (f64, f64), want: (f64, f64)) {
        assert!(
            (got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9,
            "got {got:?}, want {want:?}"
        );
    }

    #[test]
    fn the_centre_is_straight_ahead() {
        close(cam(0.0, 0.0, 0.0).bearing(320.0, 240.0), (0.0, 0.0));
    }

    #[test]
    fn right_is_negative_azimuth_and_up_is_positive_elevation() {
        close(cam(0.0, 0.0, 0.0).bearing(320.0 + FX, 240.0), (-45.0, 0.0));
        close(cam(0.0, 0.0, 0.0).bearing(320.0, 240.0 - FX), (0.0, 45.0));
    }

    #[test]
    fn mount_signs_follow_rep_103() {
        close(cam(30.0, 0.0, 0.0).bearing(320.0, 240.0), (30.0, 0.0)); // yaw left
        close(cam(0.0, 10.0, 0.0).bearing(320.0, 240.0), (0.0, -10.0)); // pitch down
        close(cam(0.0, 0.0, 90.0).bearing(320.0, 240.0 - FX), (-45.0, 0.0)); // right side down
    }

    #[test]
    fn the_conformance_cameras_load() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../protocol/fixtures/cameras"
        );
        let c = Camera::from_json(
            &std::fs::read_to_string(format!("{dir}/test-640x480-mounted.json")).unwrap(),
        )
        .unwrap();
        assert_eq!((c.width, c.height), (640, 480));
        close(c.bearing(320.0, 240.0), (30.0, -10.0));
    }

    #[test]
    fn a_bad_file_says_what_is_wrong() {
        let err = Camera::from_json(r#"{"id": "x", "resolution": [640]}"#).unwrap_err();
        assert!(err.contains("resolution"), "{err}");
        let err = Camera::from_json(
            r#"{"id": "x", "resolution": [640, 480], "intrinsics": {"fx": 0, "fy": 1, "cx": 0, "cy": 0}}"#,
        )
        .unwrap_err();
        assert!(err.contains("positive"), "{err}");
    }
}
