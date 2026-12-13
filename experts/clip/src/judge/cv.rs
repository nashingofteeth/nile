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
use nle_expert_kit::{ExpertContext, ensure_dir_inside};
use serde::Serialize;

use crate::error::Error;
use crate::frames::frames_from_bytes;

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
    /// Optional `subject_boxes` product; its face boxes become `subject` rows
    /// at the sampled source times.
    pub crop_analysis: Option<String>,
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
    /// Rows that received a `subject` point from `--crop-analysis`.
    pub subject_rows: usize,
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

    let asset_path = asset_path(context.project_root(), asset);
    if !asset_path.is_file() {
        return Err(Error::MissingAsset(asset_path.display().to_string()));
    }
    let product = match &request.crop_analysis {
        Some(hash) => {
            let record = context.analysis_record(hash)?;
            let nle_protocol::AnalysisRecord::Product { product, .. } = record else {
                return Err(Error::Invalid(format!(
                    "{hash:?} is a transcript, not a subject-box product"
                )));
            };
            crate::plan::crop_plan::check_crop_product(&product, asset, context.project_root())?;
            Some(product)
        }
        None => None,
    };

    let workspace = context.artifacts().root().to_path_buf();
    let out_target = workspace_file(&workspace, &request.out)?;
    let sheet_target = match &request.sheet {
        Some(sheet) => Some(workspace_file(&workspace, sheet)?),
        None => None,
    };
    if sheet_target.as_ref() == Some(&out_target) {
        return Err(Error::Invalid(
            "--sheet must not be the same path as --out".into(),
        ));
    }
    let keep = request.keep_frames || request.frames_dir.is_some();
    let (frames_dir, kept_name) = match (&request.frames_dir, request.keep_frames) {
        (Some(dir), _) => (
            workspace_dir(&workspace, dir)?,
            Some(dir.to_string_lossy().into_owned()),
        ),
        (None, true) => {
            let dir = PathBuf::from("cv/frames");
            (
                workspace_dir(&workspace, &dir)?,
                Some(dir.to_string_lossy().into_owned()),
            )
        }
        (None, false) => (scratch_dir(&workspace)?, None),
    };

    // Every exit path cleans the scratch stills unless the caller kept them.
    let outcome = run_window(
        context,
        request,
        asset,
        &asset_path,
        start,
        duration,
        &frames_dir,
        &out_target,
        sheet_target.as_deref(),
        product.as_deref(),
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
    out_target: &Path,
    sheet_target: Option<&Path>,
    product: Option<&nle_core::AnalysisProduct>,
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
    let mut value: serde_json::Value =
        serde_json::from_slice(&stdout).map_err(|error| Error::CvJson(error.to_string()))?;
    let subject_rows = match product {
        Some(product) => apply_subject_rows(&mut value, product),
        None => 0,
    };
    if request.crop_analysis.is_some() && subject_rows == 0 {
        return Err(Error::Invalid(
            "the crop product has no face boxes inside the sampled window".into(),
        ));
    }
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

    // 3. Validate the serialized rows *before* writing: the contract is "the
    // file plan accepts", and a bad sidecar must not replace a good artifact.
    let bytes = serde_json::to_vec(&value)
        .map_err(|error| Error::CvJson(format!("serializing the sidecar output: {error}")))?;
    let rows: usize = frames_from_bytes(&bytes, out_target)?
        .values()
        .map(Vec::len)
        .sum();
    if rows == 0 {
        return Err(Error::EmptyCvFrames);
    }
    let artifact = context.artifacts().put("cv frames", &request.out, &bytes)?;

    // 4. The optional sheet is nile's job too, with an explicit one-asset row
    // so it works without `CAM n` groups. `sheet_target` is already the
    // canonical parent's child and refused a symlink.
    let sheet = match (sheet_target, &request.sheet) {
        (Some(image), Some(sheet)) => {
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
                .arg(image);
            run_tool(command, request.timeout)?;
            let bytes = std::fs::metadata(image)
                .map_err(|error| Error::Io {
                    path: image.to_path_buf(),
                    detail: error.to_string(),
                })?
                .len();
            if bytes == 0 {
                return Err(Error::MissingSheet {
                    path: image.to_path_buf(),
                });
            }
            Some(CvSheet {
                path: sheet.to_string_lossy().into_owned(),
                bytes,
            })
        }
        _ => None,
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
        subject_rows,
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

/// Refuse a path that would leave the expert workspace lexically.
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

/// Resolve a workspace-relative file, creating its parent only inside the
/// workspace and refusing a final symlink. `--sheet` is handed to `nile`
/// directly, so this is the check that stops a pre-existing symlink from
/// redirecting the write.
fn workspace_file(workspace: &Path, path: &Path) -> Result<PathBuf, Error> {
    relative_output(path)?;
    let full = workspace.join(path);
    let parent = full
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(workspace);
    let parent = ensure_dir_inside(workspace, parent)?;
    let name = full
        .file_name()
        .ok_or_else(|| Error::Invalid(format!("{} names no file", path.display())))?;
    let target = parent.join(name);
    if let Ok(metadata) = std::fs::symlink_metadata(&target) {
        if metadata.file_type().is_symlink() {
            return Err(Error::OutsideWorkspace(path.to_path_buf()));
        }
        if metadata.is_dir() {
            return Err(Error::Io {
                path: target,
                detail: "is a directory".into(),
            });
        }
    }
    Ok(target)
}

/// Resolve a workspace-relative directory, refusing a final symlink before
/// `create_dir_all` could follow it outside.
fn workspace_dir(workspace: &Path, path: &Path) -> Result<PathBuf, Error> {
    relative_output(path)?;
    let full = workspace.join(path);
    if let Ok(metadata) = std::fs::symlink_metadata(&full) {
        if metadata.file_type().is_symlink() {
            return Err(Error::OutsideWorkspace(path.to_path_buf()));
        }
        if !metadata.is_dir() {
            return Err(Error::Io {
                path: full,
                detail: "is not a directory".into(),
            });
        }
    }
    Ok(ensure_dir_inside(workspace, &full)?)
}

fn asset_path(project_root: &Path, asset: &Asset) -> PathBuf {
    if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        project_root.join(&asset.path)
    }
}

/// A unique scratch directory inside the workspace (never `/tmp`: state lives
/// with the project, and cleanup is explicit). `create_dir` refuses a
/// pre-existing symlink instead of writing through it.
fn scratch_dir(workspace: &Path) -> Result<PathBuf, Error> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..16 {
        let hit = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = workspace.join(format!(".cv-{}-{hit}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(Error::Io {
                    path: dir,
                    detail: error.to_string(),
                });
            }
        }
    }
    Err(Error::Invalid(
        "could not create a unique scratch frame directory".into(),
    ))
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
    if !status.success() {
        // The exit status is the useful failure; a timed-out stderr reader
        // must not hide it.
        let stderr = receive(&err_rx, deadline, timeout, &program).unwrap_or_default();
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
    // A successful child can still leave a grandchild holding stdout. Wait for
    // the reader under the same deadline; an empty `Ok` would look like "the
    // sidecar returned nothing" instead of naming the hung pipe.
    receive(&out_rx, deadline, timeout, &program)
}

fn receive(
    rx: &mpsc::Receiver<Vec<u8>>,
    deadline: Option<Instant>,
    timeout: Duration,
    program: &str,
) -> Result<Vec<u8>, Error> {
    match deadline {
        Some(deadline) => rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| Error::ProcessTimeout {
                program: program.to_string(),
                timeout,
            }),
        None => rx.recv().map_err(|_| Error::ToolStart {
            program: program.to_string(),
            detail: "the output reader stopped early".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::Project;

    fn asset(duration: f64, video: bool) -> Asset {
        let probe = if video {
            nle_core::testing::Probe::new()
                .duration(duration.to_string())
                .build()
        } else {
            nle_core::testing::Probe::new()
                .duration(duration.to_string())
                .audio_only()
                .build()
        };
        Asset {
            id: 1,
            path: PathBuf::from("cam_a.mp4"),
            probe,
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

    #[test]
    #[cfg(unix)]
    fn a_grandchild_holding_stdout_hits_the_deadline() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("sleep 5 & exit 0");
        let start = Instant::now();
        let error = run_tool(command, Duration::from_millis(100))
            .expect_err("the grandchild still holds the pipe");
        assert!(matches!(error, Error::ProcessTimeout { .. }), "{error:?}");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "a successful child's grandchild must not extend the deadline"
        );
    }
}

/// Merge `subject` rows from a subject-box product into the sidecar rows.
/// The product samples the source on its own grid; a row keeps the nearest
/// covering face's centre, so `plan --frames` sees the tracked subject.
fn apply_subject_rows(value: &mut serde_json::Value, product: &nle_core::AnalysisProduct) -> usize {
    let nle_core::ProductResult::SubjectBoxes { grid, frames, .. } = &product.result else {
        return 0;
    };
    let rows = if value.is_array() {
        value.as_array_mut()
    } else {
        value
            .get_mut("frames")
            .and_then(serde_json::Value::as_array_mut)
    };
    let Some(rows) = rows else {
        return 0;
    };
    let mut applied = 0;
    for row in rows {
        let Some(t) = row.get("t").and_then(serde_json::Value::as_f64) else {
            continue;
        };
        if let Some(subject) = nearest_subject(grid, frames, t) {
            row["subject"] = subject;
            applied += 1;
        }
    }
    applied
}

/// The largest face box in the sample nearest `t` (within half a sample).
fn nearest_subject(
    grid: &nle_core::SampleGrid,
    frames: &[nle_core::FrameBoxes],
    t: f64,
) -> Option<serde_json::Value> {
    let fps = nle_core::secs_f64(&grid.fps);
    if !fps.is_finite() || fps <= 0.0 {
        return None;
    }
    let start = nle_core::secs_f64(&grid.start);
    let half = 0.5 / fps;
    let mut best: Option<(f64, f64, &nle_core::DetectedBox)> = None;
    for frame in frames {
        let distance = (start + frame.index as f64 / fps - t).abs();
        if distance > half {
            continue;
        }
        for detected in &frame.boxes {
            if detected.subject.label != "face" {
                continue;
            }
            let area = (f64::from(detected.rect.w) / 1_000_000.0)
                * (f64::from(detected.rect.h) / 1_000_000.0);
            if area <= 0.0 {
                continue;
            }
            let better = match &best {
                None => true,
                Some((near, size, _)) => {
                    distance < *near - f64::EPSILON
                        || ((distance - *near).abs() <= f64::EPSILON && area > *size)
                }
            };
            if better {
                best = Some((distance, area, detected));
            }
        }
    }
    best.map(|(_, _, detected)| {
        let rect = detected.rect;
        let x = (f64::from(rect.x) + f64::from(rect.w) / 2.0) / 1_000_000.0;
        let y = (f64::from(rect.y) + f64::from(rect.h) / 2.0) / 1_000_000.0;
        let frac = (f64::from(rect.w) / 1_000_000.0) * (f64::from(rect.h) / 1_000_000.0);
        serde_json::json!({"x": round4(x), "y": round4(y), "frac": round4(frac)})
    })
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod subject_tests {
    use super::*;
    use nle_core::{BoxRect, DetectedBox, FrameBoxes, SampleGrid, Seconds, SubjectKey};

    fn grid() -> SampleGrid {
        SampleGrid {
            start: Seconds::from_integer(0),
            fps: Seconds::from_integer(2),
            width: 10,
            height: 10,
        }
    }

    fn face(index: u64, x: u32, y: u32, w: u32, h: u32) -> FrameBoxes {
        FrameBoxes {
            index,
            boxes: vec![DetectedBox {
                subject: SubjectKey {
                    label: "face".into(),
                    id: None,
                },
                rect: BoxRect { x, y, w, h },
                confidence_milli: 1000,
            }],
        }
    }

    #[test]
    fn the_nearest_face_becomes_a_normalized_subject_point() {
        let frames = vec![
            face(0, 100_000, 200_000, 100_000, 200_000),
            face(1, 500_000, 500_000, 200_000, 200_000),
        ];
        let first = nearest_subject(&grid(), &frames, 0.1).expect("first frame");
        assert_eq!(first["x"], 0.15);
        assert_eq!(first["y"], 0.3);
        assert_eq!(first["frac"], 0.02);
        let second = nearest_subject(&grid(), &frames, 0.5).expect("second frame");
        assert_eq!(second["x"], 0.6);
        assert!(nearest_subject(&grid(), &frames, 2.0).is_none());
    }

    #[test]
    fn apply_subject_rows_skips_an_untimed_row() {
        let product = nle_core::AnalysisProduct {
            version: nle_core::analysis::PRODUCT_VERSION,
            analyzer: nle_core::AnalyzerInfo {
                name: "color-boxes".into(),
                version: 1,
            },
            sample: nle_core::ProductSample {
                version: nle_core::analysis::SAMPLE_VERSION,
                key: "0".repeat(16),
                params: "0".repeat(16),
                source: nle_core::SourceSignature {
                    source: "/m.mp4".into(),
                    source_arg: "/m.mp4".into(),
                    source_size: 1,
                    source_mtime_secs: 0,
                    source_mtime_nanos: 0,
                },
            },
            result: nle_core::ProductResult::SubjectBoxes {
                grid: grid(),
                labels: vec!["face".into()],
                floor_milli: 0,
                frames: vec![face(0, 100_000, 100_000, 100_000, 100_000)],
            },
        };
        let mut value = serde_json::json!({"frames":[
            {"t": 0.0}, {"cam": 1}
        ]});
        apply_subject_rows(&mut value, &product);
        assert_eq!(value["frames"][0]["subject"]["x"], 0.15);
        assert!(value["frames"][1].get("subject").is_none());
    }
}
