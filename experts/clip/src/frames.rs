//! Per-frame CV rows for the clip angle backstops.
//!
//! The sidecar's `--faces` output is one row per sampled frame. The backstops
//! need the frame time and the frame's face/work signals; this module reads
//! that contract (the angle planner receives source seconds).

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::error::Error;

/// A normalized point with an optional area fraction.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Point {
    /// Horizontal centre 0..1.
    #[serde(default)]
    pub x: Option<f64>,
    /// Area fraction (material/vivid boxes).
    #[serde(default)]
    pub frac: Option<f64>,
}

/// One detected face.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Face {
    /// Horizontal centre 0..1.
    #[serde(default)]
    pub x: Option<f64>,
    /// Face width 0..1.
    #[serde(default)]
    pub w: Option<f64>,
    /// Gaze yaw (large = looking off camera).
    #[serde(default)]
    pub yaw: Option<f64>,
}

/// One sampled frame.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Frame {
    /// Camera number.
    #[serde(default)]
    pub cam: Option<u32>,
    /// Source seconds.
    #[serde(default)]
    pub t: Option<f64>,
    /// Laplacian focus.
    #[serde(default)]
    pub sharp: Option<f64>,
    /// Detected faces.
    #[serde(default)]
    pub faces: Vec<Face>,
    /// Vivid work region.
    #[serde(default)]
    pub vivid: Option<Point>,
    /// Static subject region.
    #[serde(default)]
    pub subject: Option<Point>,
    /// Pale material region.
    #[serde(default)]
    pub material: Option<Point>,
}

/// Frames by camera, sorted by time.
pub type FrameSet = BTreeMap<u32, Vec<Frame>>;

/// Read `{"frames":[…]}` or a bare array and group it by camera.
pub fn read_frames(path: &Path) -> Result<FrameSet, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let rows = value.get("frames").cloned().unwrap_or(value);
    let rows: Vec<Frame> = serde_json::from_value(rows).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let mut frames: FrameSet = BTreeMap::new();
    let mut seen = 0;
    let mut timed = 0;
    for row in rows {
        seen += 1;
        let (Some(cam), Some(t)) = (row.cam, row.t) else {
            continue;
        };
        if !t.is_finite() {
            continue;
        }
        timed += 1;
        frames.entry(cam).or_default().push(row);
    }
    if seen > 0 && timed == 0 {
        return Err(Error::Invalid(
            "frames need source time `t` on each row; add it from the sample plan".into(),
        ));
    }
    for rows in frames.values_mut() {
        rows.sort_by(|left, right| {
            left.t
                .unwrap_or_default()
                .total_cmp(&right.t.unwrap_or_default())
        });
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_rows_by_camera_and_skips_untimed_rows() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("frames.json");
        std::fs::write(
            &path,
            r#"{"frames":[
              {"cam":2,"t":2.0,"sharp":10,"faces":[]},
              {"cam":1,"t":3.0,"faces":[{"yaw":0.3}]},
              {"cam":1,"t":1.0,"faces":[]},
              {"cam":1,"faces":[]}
            ]}"#,
        )
        .expect("frames");
        let frames = read_frames(&path).expect("read");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[&1].len(), 2);
        assert_eq!(frames[&1][0].t, Some(1.0));
        assert_eq!(frames[&2][0].t, Some(2.0));
    }

    #[test]
    fn a_bare_array_and_an_untimed_document_are_handled() {
        let dir = tempfile::tempdir().expect("temp dir");
        let bare = dir.path().join("bare.json");
        std::fs::write(&bare, r#"[{"cam":1,"t":1.0}]"#).expect("bare");
        assert_eq!(read_frames(&bare).expect("bare").len(), 1);
        let untimed = dir.path().join("untimed.json");
        std::fs::write(&untimed, r#"{"frames":[{"cam":1,"faces":[]}]}"#).expect("untimed");
        let error = read_frames(&untimed).expect_err("untimed");
        assert!(error.to_string().contains("source time"), "{error}");
    }
}
