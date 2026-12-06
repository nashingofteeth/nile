//! `clipgen cv`: turn one pooled video window into the per-frame rows the
//! planner reads (`--frames`, and therefore `subjects`/`speakers`).
//!
//! The expert stays a protocol client: `nile frames` does the sampling and
//! `nile sheet` the tiling, and `python/ml/visual_cv.py` does the pixels. This
//! module only sequences them with argv (never a shell) and checks the result
//! with [`crate::read_frames`], so a broken sidecar fails here instead of
//! surfacing as an empty planner later.
//!
//! Decide from apply: [`window`] and [`resolve_asset`] are pure and run before
//! any child is spawned, which is why a bad asset or window never reaches
//! ffmpeg.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use nle_core::{ArtifactRef, Asset, Project, Seconds, secs_f64};
use nle_expert_kit::ExpertContext;
use serde::Serialize;

use crate::error::Error;

/// Everything `clipgen cv` needs, already parsed and resolved by the caller.
#[derive(Debug, Clone)]
pub struct CvRequest {
    /// Pooled asset name (matched by file name).
    pub asset: String,
    /// Source window start.
    pub start: Seconds,
    /// Source window length; `None` samples to the asset's end.
    pub duration: Option<Seconds>,
    /// Sampling rate (exact; forwarded as `n/d`).
    pub fps: Seconds,
    /// Per-frame JSON path, relative to the expert workspace.
    pub out: PathBuf,
    /// Optional contact sheet, relative to the expert workspace.
    pub sheet: Option<PathBuf>,
    /// Camera number stamped on every row (1-based).
    pub cam: u32,
    /// Sample width in pixels.
    pub width: u32,
    /// Sample height in pixels.
    pub height: u32,
    /// Optional ONNX face model handed to `visual_cv.py`.
    pub face_model: Option<PathBuf>,
    /// Optional ONNX landmark model handed to `visual_cv.py`.
    pub landmark_model: Option<PathBuf>,
    /// Python interpreter.
    pub python: PathBuf,
    /// `visual_cv.py` path.
    pub script: PathBuf,
    /// `nile` binary used for `frames` and `sheet`.
    pub nile: PathBuf,
    /// Deadline for each child process.
    pub timeout: Duration,
    /// Keep the PPM frames at this workspace-relative path.
    pub frames_dir: Option<PathBuf>,
    /// Keep the PPM frames under `cv/frames` instead of deleting them.
    pub keep_frames: bool,
    /// Accept rows from a sidecar that reports no face detector.
    pub allow_no_faces: bool,
}

/// The report printed by `clipgen cv`.
#[derive(Debug, Serialize)]
pub struct CvReport {
    /// The pooled asset that was sampled.
    pub asset: CvAsset,
    /// The exact sampled window and row camera.
    pub window: CvWindow,
    /// The written per-frame JSON.
    pub frames: ArtifactRef,
    /// Rows the planner will read.
    pub rows: usize,
    /// The optional contact sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<CvSheet>,
    /// `visual_cv.py`'s detector claim.
    pub faces_available: bool,
    /// Detector backend name, when the sidecar named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_backend: Option<String>,
    /// Whether mouth-aspect rows are usable, when the sidecar said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mouth_available: Option<bool>,
    /// Where the PPM evidence was kept, when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames_dir: Option<String>,
}

/// Asset identity in the report.
#[derive(Debug, Serialize)]
pub struct CvAsset {
    /// Pooled asset id.
    pub id: u32,
    /// Recording file name.
    pub name: String,
}

/// Window in the report; times stay exact rationals.
#[derive(Debug, Serialize)]
pub struct CvWindow {
    /// Source start (`n/d`).
    pub start: String,
    /// Window length (`n/d`).
    pub duration: String,
    /// Sampling rate (`n/d`).
    pub fps: String,
    /// Camera number stamped on the rows.
    pub cam: u32,
}

/// Contact sheet in the report.
#[derive(Debug, Serialize)]
pub struct CvSheet {
    /// Workspace-relative image path.
    pub path: String,
    /// Image size in bytes.
    pub bytes: u64,
}

/// The repo sidecar, used when neither `--cv-script` nor `CLIPGEN_CV_SCRIPT`
/// names one. `CARGO_MANIFEST_DIR` is a build-time path: an installed binary
/// must override it, which the typed [`Error::MissingCvScript`] says.
pub fn default_cv_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../python/ml/visual_cv.py")
        .to_path_buf()
}

/// Build the rows for one window: sample through `nile frames`, run the
/// sidecar, validate with the planner's reader, then (optionally) tile a sheet.
pub fn cv(context: &mut ExpertContext, request: &CvRequest) -> Result<CvReport, Error> {
    // Resolve and validate before spawning anything: a bad asset, a window
    // past the media, or a missing sidecar is a clear refusal, not an ffmpeg
    // failure with a less useful message.
    let project = context.show()?;
    let asset = resolve_asset(&project, &request.asset)?;
    if asset.video_size().is_none() {
        return Err(Error::NoVideoAsset { asset: asset.id });
    }
    let (start, duration) = window(asset, request.start, request.duration)?;
    if request.cam == 0 {
        return Err(Error::Invalid("--cam is 1-based, got 0".into()));
    }
    if request.width == 0 || request.height == 0 {
        return Err(Error::Invalid(
            "--width and --height must be at least 1".into(),
        ));
    }
    if !request.script.is_file() {
        return Err(Error::MissingCvScript {
            path: request.script.clone(),
        });
    }
    relative_output(&request.out)?;
    if let Some(sheet) = &request.sheet {
        relative_output(sheet)?;
    }
    if let Some(dir) = &request.frames_dir {
        relative_output(dir)?;
    }

    let asset_path = asset_path(context.project_root(), asset);
    if !asset_path.is_file() {
        return Err(Error::MissingAsset(asset_path.display().to_string()));
    }

    let workspace = context.artifacts().root().to_path_buf();
    let keep = request.keep_frames || request.frames_dir.is_some();
    let (frames_dir, kept_name) = match (&request.frames_dir, request.keep_frames) {
        (Some(dir), _) => (
            workspace.join(dir),
            Some(dir.to_string_lossy().into_owned()),
        ),
        (None, true) => {
            let dir = PathBuf::from("cv/frames");
            (
                workspace.join(&dir),
                Some(dir.to_string_lossy().into_owned()),
            )
        }
        (None, false) => (scratch_dir(&workspace), None),
    };
    if let Some(name) = &kept_name {
        std::fs::create_dir_all(workspace.join(name)).map_err(|error| Error::Io {
            path: workspace.join(name),
            detail: error.to_string(),
        })?;
    }

    // Every exit path cleans the scratch stills unless the caller kept them.
    let outcome = run_window(
        context,
        request,
        asset,
        &asset_path,
        start,
        duration,
        &frames_dir,
        &workspace,
        kept_name,
    );
    if !keep {
        let _ = std::fs::remove_dir_all(&frames_dir);
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn run_window(
    context: &ExpertContext,
    request: &CvRequest,
    asset: &Asset,
    asset_path: &Path,
    start: Seconds,
    duration: Seconds,
    frames_dir: &Path,
    workspace: &Path,
    kept_name: Option<String>,
) -> Result<CvReport, Error> {
    // 1. nile writes the PPMs and the manifest `visual_cv.py` reads for `t`.
    let mut frames_command = Command::new(&request.nile);
    frames_command
        .current_dir(context.project_root())
        .arg("frames")
        .arg("--asset")
        .arg(asset.id.to_string())
        .arg("--start")
        .arg(decimal(start))
        .arg("--duration")
        .arg(decimal(duration))
        .arg("--fps")
        .arg(rate(request.fps))
        .arg("--width")
        .arg(request.width.to_string())
        .arg("--height")
        .arg(request.height.to_string())
        .arg("--out")
        .arg(frames_dir);
    run_tool(frames_command, request.timeout)?;
    if !frames_dir.is_dir() || !frames_dir.join("manifest.json").is_file() {
        return Err(Error::MissingCvFrames {
            path: frames_dir.to_path_buf(),
        });
    }

    // 2. The sidecar. `--cam` stamps `cam:` on `frame_*.ppm` rows, which would
    // otherwise be null and then skipped by `read_frames`.
    let mut sidecar = Command::new(&request.python);
    sidecar
        .arg(&request.script)
        .arg("--frames-dir")
        .arg(frames_dir)
        .arg("--out")
        .arg("-")
        .arg("--faces")
        .arg("--cam")
        .arg(request.cam.to_string());
    if let Some(model) = &request.face_model {
        sidecar.arg("--face-model").arg(model);
    }
    if let Some(model) = &request.landmark_model {
        sidecar.arg("--landmark-model").arg(model);
    }
    let stdout = run_tool(sidecar, request.timeout)?;
    let value: serde_json::Value =
        serde_json::from_slice(&stdout).map_err(|error| Error::CvJson(error.to_string()))?;
    let face_backend = value
        .get("faceBackend")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let mouth_available = value
        .get("mouthAvailable")
        .and_then(serde_json::Value::as_bool);
    // A sidecar without the key cannot claim a detector either: refuse unless
    // the caller explicitly asked for luma/motion-only rows.
    let faces_available = value
        .get("facesAvailable")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if !faces_available && !request.allow_no_faces {
        return Err(Error::NoFaceDetector);
    }
    let has_rows = value
        .get("frames")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rows| !rows.is_empty());
    if !has_rows {
        return Err(Error::EmptyCvFrames);
    }

    // 3. Write through the store, then re-read with the planner's own reader:
    // the contract is "the file plan accepts", not "the sidecar returned JSON".
    let bytes = serde_json::to_vec(&value)
        .map_err(|error| Error::CvJson(format!("serializing the sidecar output: {error}")))?;
    let artifact = context.artifacts().put("cv frames", &request.out, &bytes)?;
    let written = workspace.join(&request.out);
    let rows = match crate::read_frames(&written) {
        Ok(frames) => frames.values().map(Vec::len).sum(),
        Err(error) => {
            let _ = std::fs::remove_file(&written);
            return Err(error);
        }
    };

    // 4. The optional sheet is nile's job too, with an explicit one-asset row
    // so it works without `CAM n` groups.
    let sheet = match &request.sheet {
        Some(sheet) => {
            let image = workspace.join(sheet);
            let row = format!("{}={}", request.cam, asset_path.display());
            let mut command = Command::new(&request.nile);
            command
                .current_dir(context.project_root())
                .arg("sheet")
                .arg("--cam")
                .arg(&row)
                .arg("--start")
                .arg(decimal(start))
                .arg("--end")
                .arg(decimal(start + duration))
                .arg("--columns")
                .arg("3")
                .arg("--width")
                .arg("320")
                .arg("--out")
                .arg(&image);
            run_tool(command, request.timeout)?;
            let bytes = std::fs::metadata(&image)
                .map_err(|error| Error::Io {
                    path: image.clone(),
                    detail: error.to_string(),
                })?
                .len();
            if bytes == 0 {
                return Err(Error::MissingSheet { path: image });
            }
            Some(CvSheet {
                path: sheet.to_string_lossy().into_owned(),
                bytes,
            })
        }
        None => None,
    };

    let name = asset
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| asset.path.display().to_string());
    Ok(CvReport {
        asset: CvAsset { id: asset.id, name },
        window: CvWindow {
            start: exact(start),
            duration: exact(duration),
            fps: exact(request.fps),
            cam: request.cam,
        },
        frames: artifact,
        rows,
        sheet,
        faces_available,
        face_backend,
        mouth_available,
        frames_dir: kept_name,
    })
}

/// Find the pooled asset by file name, like `select --asset`.
pub fn resolve_asset<'a>(project: &'a Project, name: &str) -> Result<&'a Asset, Error> {
    let wanted = Path::new(name).file_name();
    project
        .media
        .iter()
        .find(|asset| asset.path.file_name() == wanted)
        .ok_or_else(|| Error::MissingAsset(name.to_string()))
}

/// Check the window against the asset's probed duration before sampling.
pub fn window(
    asset: &Asset,
    start: Seconds,
    duration: Option<Seconds>,
) -> Result<(Seconds, Seconds), Error> {
    let media = asset.duration().ok_or_else(|| {
        Error::Invalid(format!(
            "asset {:?} has no probed duration, so it has no window to sample",
            asset.path.display().to_string()
        ))
    })?;
    if start < Seconds::from_integer(0) {
        return Err(Error::Invalid("--start must not be negative".into()));
    }
    if start >= media {
        return Err(Error::Invalid(format!(
            "--start {} is at or past the asset's {} s",
            decimal(start),
            decimal(media)
        )));
    }
    let duration = duration.unwrap_or(media - start);
    if duration <= Seconds::from_integer(0) {
        return Err(Error::Invalid("--duration must be positive".into()));
    }
    let end = start + duration;
    if end > media {
        return Err(Error::Invalid(format!(
            "the window ends at {} s, past the asset's {} s",
            decimal(end),
            decimal(media)
        )));
    }
    Ok((start, duration))
}

/// Refuse a path that would leave the expert workspace. The artifact store
/// repeats this check for the JSON; the sheet and kept frames go through nile
/// directly, so they need it here.
fn relative_output(path: &Path) -> Result<(), Error> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(Error::OutsideWorkspace(path.to_path_buf()));
    }
    Ok(())
}

fn asset_path(project_root: &Path, asset: &Asset) -> PathBuf {
    if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        project_root.join(&asset.path)
    }
}

/// A unique scratch directory inside the workspace (never `/tmp`: state lives
/// with the project, and cleanup is explicit).
fn scratch_dir(workspace: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let hit = COUNTER.fetch_add(1, Ordering::Relaxed);
    workspace.join(format!(".cv-{}-{hit}", std::process::id()))
}

/// Exact rational spelling for a report field.
fn exact(value: Seconds) -> String {
    format!("{}/{}", value.numer(), value.denom())
}

/// `nile frames` takes a rational rate; seconds-like fields take a decimal.
fn rate(value: Seconds) -> String {
    exact(value)
}

fn decimal(value: Seconds) -> String {
    format!("{:.6}", secs_f64(&value))
}

/// Run a child with argv (never a shell), capture its stdout, and keep the
/// deadline from turning a hung sidecar into a stuck expert.
fn run_tool(mut command: Command, timeout: Duration) -> Result<Vec<u8>, Error> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Error::ToolStart {
            program: program.clone(),
            detail: error.to_string(),
        })?;
    let mut stdout = child.stdout.take().ok_or_else(|| Error::ToolStart {
        program: program.clone(),
        detail: "stdout was not piped".into(),
    })?;
    let mut stderr = child.stderr.take().ok_or_else(|| Error::ToolStart {
        program: program.clone(),
        detail: "stderr was not piped".into(),
    })?;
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
        if let Some(status) = child.try_wait().map_err(|error| Error::ToolStart {
            program: program.clone(),
            detail: error.to_string(),
        })? {
            break status;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::ProcessTimeout { program, timeout });
        }
        thread::sleep(Duration::from_millis(25));
    };
    let receive = |rx: &mpsc::Receiver<Vec<u8>>| {
        deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .map_or_else(|| rx.recv().ok(), |wait| rx.recv_timeout(wait).ok())
            .unwrap_or_default()
    };
    let stdout = receive(&out_rx);
    let stderr = receive(&err_rx);
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr).trim().to_string();
        return Err(Error::ToolFailed {
            program,
            status: status.to_string(),
            detail: if detail.is_empty() {
                "no stderr".into()
            } else {
                detail
            },
        });
    }
    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Project;
    use nle_core::media::{RawFormat, RawProbe, RawStream};

    fn asset(duration: f64, video: bool) -> Asset {
        let streams = if video {
            vec![RawStream {
                index: 0,
                codec_type: Some("video".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..RawStream::default()
            }]
        } else {
            vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                ..RawStream::default()
            }]
        };
        Asset {
            id: 1,
            path: PathBuf::from("cam_a.mp4"),
            probe: RawProbe {
                streams,
                format: RawFormat {
                    duration: Some(duration.to_string()),
                    ..RawFormat::default()
                },
            },
        }
    }

    #[test]
    fn a_window_is_checked_before_sampling() {
        let media = asset(6.0, true);
        let (start, duration) = window(
            &media,
            Seconds::from_integer(1),
            Some(Seconds::from_integer(2)),
        )
        .unwrap();
        assert_eq!(start, Seconds::from_integer(1));
        assert_eq!(duration, Seconds::from_integer(2));

        // Omitted duration runs to the end.
        let (_, duration) = window(&media, Seconds::new(3, 2), None).expect("to the end");
        assert_eq!(duration, Seconds::new(9, 2));

        let error = window(
            &media,
            Seconds::from_integer(5),
            Some(Seconds::from_integer(2)),
        )
        .expect_err("past the end");
        assert!(error.to_string().contains("past the asset"), "{error}");
        let error = window(&media, Seconds::from_integer(6), None).expect_err("at the end");
        assert!(error.to_string().contains("at or past"), "{error}");
        let error = window(
            &media,
            Seconds::from_integer(0),
            Some(Seconds::from_integer(0)),
        )
        .expect_err("zero duration");
        assert!(error.to_string().contains("positive"), "{error}");
    }

    #[test]
    fn the_asset_is_found_by_file_name_and_must_have_picture() {
        let mut project = Project::new();
        project.media = vec![asset(6.0, true)];
        assert_eq!(resolve_asset(&project, "./cam_a.mp4").unwrap().id, 1);
        let error = resolve_asset(&project, "nope.mp4").expect_err("missing");
        assert!(error.to_string().contains("not pooled"), "{error}");
    }

    #[test]
    fn outputs_must_stay_inside_the_workspace() {
        assert!(relative_output(Path::new("cv/frames.json")).is_ok());
        for bad in ["/tmp/frames.json", "../frames.json", ""] {
            assert!(relative_output(Path::new(bad)).is_err(), "{bad}");
        }
    }
}
