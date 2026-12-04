//! Run the Python visual sidecar over `nile frames` PPM evidence.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::CourseError;
use crate::visual::FrameSample;

/// Python and script used for the CV call.
#[derive(Debug, Clone)]
pub struct CvOptions {
    /// Python interpreter.
    pub python: PathBuf,
    /// `visual_cv.py` path.
    pub script: PathBuf,
}

impl Default for CvOptions {
    fn default() -> Self {
        Self {
            python: PathBuf::from("python3"),
            script: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python/ml/visual_cv.py"),
        }
    }
}

/// Run the sidecar and parse its frame rows.
pub fn run_cv(
    frames_dir: &Path,
    sheet: Option<&Path>,
    options: &CvOptions,
) -> Result<Vec<FrameSample>, CourseError> {
    let mut command = Command::new(&options.python);
    command
        .arg(&options.script)
        .arg("--frames-dir")
        .arg(frames_dir)
        .arg("--out")
        .arg("-")
        .arg("--faces");
    if let Some(sheet) = sheet {
        command.arg("--sheet").arg(sheet);
    }
    let output = command.output().map_err(|error| {
        CourseError::Mining(format!("starting {}: {error}", options.python.display()))
    })?;
    if !output.status.success() {
        return Err(CourseError::Mining(format!(
            "visual_cv exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| CourseError::Mining(format!("visual_cv JSON did not parse: {error}")))?;
    let rows = value
        .get("frames")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| CourseError::Mining("visual_cv did not return frame rows".into()))?;
    Ok(rows.iter().filter_map(FrameSample::from_json).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_script_is_the_repo_sidecar() {
        let path = CvOptions::default().script;
        assert!(
            path.ends_with("python/ml/visual_cv.py"),
            "{}",
            path.display()
        );
    }
}
