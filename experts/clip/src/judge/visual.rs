//! Per-camera CV scores from clipgen's `visual_cv.py`.
//!
//! The sidecar's score mode emits `{"per_cam": {"1": {score, sharp, luma,
//! frames_with_face, frames, motion}}}`. That document is the deterministic
//! input the visual angle judge consumes; this module reads and validates it.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// One camera's score, matching the sidecar's `score_images` keys.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CamScore {
    /// Heuristic 0..1 pre-filter score.
    pub score: f64,
    /// Mean Laplacian variance (focus).
    pub sharp: f64,
    /// Mean luma.
    pub luma: f64,
    /// Frames with at least one face.
    pub frames_with_face: usize,
    /// Frames in the group.
    pub frames: usize,
    /// Mean optical-flow magnitude.
    pub motion: f64,
}

/// Camera number to score, in ascending order.
pub type PerCam = BTreeMap<u32, CamScore>;

/// Read a sidecar `per_cam` document, or a bare camera map.
///
/// The `--faces` row list is a different shape; a document with `frames` and
/// no `per_cam` is refused rather than silently scored as empty.
pub fn read_per_cam(path: &Path) -> Result<PerCam, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    if value.get("per_cam").is_none() && value.get("frames").is_some() {
        return Err(Error::Invalid(
            "visual-score needs the sidecar's per_cam document, not --faces rows".into(),
        ));
    }
    let wrapped = value.get("per_cam").cloned();
    if wrapped.is_none() && value.as_object().is_some_and(|object| object.is_empty()) {
        return Err(Error::Invalid(
            "empty per_cam document; write {\"per_cam\":{}} for no cameras".into(),
        ));
    }
    let per_cam = wrapped.unwrap_or(value);
    serde_json::from_value(per_cam).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &tempfile::TempDir, name: &str, text: &str) -> std::path::PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, text).expect("write");
        path
    }

    #[test]
    fn reads_a_wrapped_document_and_a_bare_map() {
        let dir = tempfile::tempdir().expect("temp dir");
        let wrapped = write(
            &dir,
            "wrapped.json",
            r#"{"per_cam":{"2":{"score":0.664,"sharp":724.8,"luma":93.9,
                "frames_with_face":0,"frames":161,"motion":1.658}}}"#,
        );
        let per_cam = read_per_cam(&wrapped).expect("wrapped");
        assert_eq!(per_cam[&2].score, 0.664);
        assert_eq!(per_cam[&2].frames, 161);
        let bare = write(
            &dir,
            "bare.json",
            r#"{"1":{"score":0.421,"sharp":93.0,"luma":78.3,
                "frames_with_face":0,"frames":161,"motion":0.521}}"#,
        );
        let per_cam = read_per_cam(&bare).expect("bare");
        assert_eq!(per_cam[&1].score, 0.421);
    }

    #[test]
    fn an_empty_bare_object_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let empty = write(&dir, "empty.json", "{}");
        let error = read_per_cam(&empty).expect_err("empty bare object");
        assert!(error.to_string().contains("per_cam"), "{error}");
        let wrapped = write(&dir, "wrapped-empty.json", r#"{"per_cam":{}}"#);
        assert!(read_per_cam(&wrapped).expect("wrapped empty").is_empty());
    }

    #[test]
    fn frames_rows_are_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            &dir,
            "rows.json",
            r#"{"frames":[{"cam":1,"sharp":1.0,"luma":110.0,"faces":[]}]}"#,
        );
        let error = read_per_cam(&path).expect_err("frames rows");
        assert!(error.to_string().contains("per_cam"), "{error}");
    }

    #[test]
    fn malformed_and_missing_fields_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let malformed = write(&dir, "bad.json", "{");
        assert!(read_per_cam(&malformed).is_err());
        let missing = write(&dir, "missing.json", r#"{"per_cam":{"1":{"score":0.4}}}"#);
        assert!(read_per_cam(&missing).is_err());
    }
}
