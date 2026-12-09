//! Run the Python visual sidecar over `nile frames` PPM evidence.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::error::CourseError;
use crate::visual::FrameSample;

/// Python and script used for the CV call.
#[derive(Debug, Clone)]
pub struct CvOptions {
    /// Python interpreter.
    pub python: PathBuf,
    /// `visual_cv.py` path.
    pub script: PathBuf,
    /// Fallback camera for `nile frames` names (`frame_0001.ppm`).
    pub cam: Option<i64>,
    /// Optional face model for the sidecar's detector.
    pub face_model: Option<PathBuf>,
    /// Deadline for the sidecar.
    pub timeout: Duration,
}

impl Default for CvOptions {
    fn default() -> Self {
        Self {
            python: PathBuf::from("python3"),
            script: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python/ml/visual_cv.py"),
            cam: None,
            face_model: None,
            timeout: Duration::from_secs(900),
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
    if let Some(cam) = options.cam {
        command.arg("--cam").arg(cam.to_string());
    }
    if let Some(model) = &options.face_model {
        command.arg("--face-model").arg(model);
    }
    if let Some(sheet) = sheet {
        command.arg("--sheet").arg(sheet);
    }
    let (status, stdout, stderr) = run_with_timeout(command, options.timeout)?;
    if !status.success() {
        return Err(CourseError::Mining(format!(
            "visual_cv exited {status}: {}",
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(&stdout)
        .map_err(|error| CourseError::Mining(format!("visual_cv JSON did not parse: {error}")))?;
    let rows = value
        .get("frames")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| CourseError::Mining("visual_cv did not return frame rows".into()))?;
    let faces_available = value
        .get("facesAvailable")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let mouth_available = value
        .get("mouthAvailable")
        .and_then(serde_json::Value::as_bool);
    let mut frames: Vec<FrameSample> = rows.iter().filter_map(FrameSample::from_json).collect();
    for frame in &mut frames {
        frame.faces_available = Some(faces_available);
        if frame.mouth_available.is_none() {
            frame.mouth_available = mouth_available;
        }
    }
    Ok(frames)
}

fn run_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), CourseError> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| CourseError::Mining(format!("starting visual_cv: {error}")))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| CourseError::Mining("visual_cv stdout was not piped".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| CourseError::Mining("visual_cv stderr was not piped".into()))?;
    let (out_tx, out_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        let _ = out_tx.send(bytes);
    });
    let (err_tx, err_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        let _ = err_tx.send(bytes);
    });
    let deadline = Instant::now().checked_add(timeout);
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| CourseError::Mining(format!("waiting for visual_cv: {error}")))?
        {
            break status;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CourseError::Mining(format!(
                "visual_cv did not finish within {timeout:?}"
            )));
        }
        thread::sleep(Duration::from_millis(25));
    };
    let receive = |rx: &mpsc::Receiver<Vec<u8>>| {
        deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .map_or_else(|| rx.recv().ok(), |wait| rx.recv_timeout(wait).ok())
            .unwrap_or_default()
    };
    Ok((status, receive(&out_rx), receive(&err_rx)))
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
