//! Per-frame CV rows for the clip angle backstops.
//!
//! The sidecar's `--faces` output is one row per sampled frame but omits the
//! source time. The backstops need it, so this reader consumes the same rows
//! augmented with `t` (source seconds) from the sample plan.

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
    /// Vertical centre 0..1.
    #[serde(default)]
    pub y: Option<f64>,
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
    /// Mouth-aspect ratio (speaking activity).
    #[serde(default)]
    pub mar: Option<f64>,
    /// Lower-face mouth/jaw pixel motion between consecutive frames.
    #[serde(default)]
    pub mouth_motion: Option<f64>,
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
    /// Recording part, when the media is split.
    #[serde(default)]
    pub part: Option<u32>,
    /// Laplacian focus.
    #[serde(default)]
    pub sharp: Option<f64>,
    /// Mean luma of the left, centre and right thirds.
    #[serde(default)]
    pub luma3: Option<[f64; 3]>,
    /// Detected faces.
    #[serde(default)]
    pub faces: Vec<Face>,
    /// Vivid work region.
    #[serde(default)]
    pub vivid: Option<Point>,
    /// Bright neutral work material (petals, paper, pale workpieces).
    #[serde(default)]
    pub pale: Option<Point>,
    /// Static subject region.
    #[serde(default)]
    pub subject: Option<Point>,
    /// Pale material region.
    #[serde(default)]
    pub material: Option<Point>,
    /// Material region on the left half, when a second worker is present.
    #[serde(default)]
    pub material_left: Option<Point>,
    /// Material region on the right half.
    #[serde(default)]
    pub material_right: Option<Point>,
    /// Motion centroid of the changed pixels (hands, tools, moving work).
    #[serde(default)]
    pub motion: Option<Point>,
}

/// Frames by camera, sorted by time.
pub type FrameSet = BTreeMap<u32, Vec<Frame>>;

/// Read `{"frames":[…]}` or a bare array and group it by camera.
pub fn read_frames(path: &Path) -> Result<FrameSet, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    frames_from_bytes(&bytes, path)
}

/// Validate a serialized per-frame document without writing it first, so a
/// caller can refuse a bad sidecar before replacing a good artifact.
pub(crate) fn frames_from_bytes(bytes: &[u8], path: &Path) -> Result<FrameSet, Error> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|error| Error::Json {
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
        let Some(_) = row.t.filter(|value| value.is_finite()) else {
            continue;
        };
        timed += 1;
        let Some(cam) = row.cam else {
            continue;
        };
        frames.entry(cam).or_default().push(row);
    }
    if seen > 0 && timed == 0 {
        return Err(Error::Invalid(
            "frames need source time `t` on each row; add it from the sample plan".into(),
        ));
    }
    if seen > 0 && frames.is_empty() {
        return Err(Error::Invalid(
            "frames need a camera number `cam` on each timed row".into(),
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
              {"cam":2,"t":2.0,"sharp":10,"luma3":[40,60,80],"faces":[]},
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
        assert_eq!(frames[&2][0].luma3, Some([40.0, 60.0, 80.0]));
    }

    #[test]
    fn the_checked_in_rows_carry_luma3_vivid_and_subject() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/cv-rows.json");
        let frames = read_frames(&path).expect("fixture rows");
        let rows: Vec<&Frame> = frames.values().flatten().collect();
        assert!(rows.iter().any(|row| row.luma3.is_some()), "luma3");
        assert!(rows.iter().any(|row| row.vivid.is_some()), "vivid");
        assert!(rows.iter().any(|row| row.subject.is_some()), "subject");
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
        let empty = dir.path().join("empty.json");
        std::fs::write(&empty, r#"{"frames":[]}"#).expect("empty");
        assert!(read_frames(&empty).expect("empty").is_empty());
        let no_cam = dir.path().join("no-cam.json");
        std::fs::write(&no_cam, r#"{"frames":[{"t":1.0}]}"#).expect("no cam");
        let error = read_frames(&no_cam).expect_err("no cam");
        assert!(error.to_string().contains("camera number"), "{error}");
    }
}
