use nle_store::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use nle_core::jobs::{JobExport, JobRecord, copy_path, partial_path};
use nle_core::{Project, RenderReport, Seconds, secs_f64};
use nle_ffmpeg::FfmpegError;
use nle_store::JobStore;

use crate::cmd::export::{ExportOptions, QualityPreset};
use crate::log;

use super::publish::publish_job_output;

/// Why a single render stopped. Cancellation is not a failure: the queue maps
/// it to `JobState::Cancelled`.
#[derive(Debug)]
pub(crate) enum JobRunError {
    Cancelled,
    Failed(String),
}

/// Removes a job's hidden render temp and publish staging path on every exit
/// from the renderer, including a panic unwind. Publish consumes the temp on
/// success; this guard keeps a failed or panicked worker from leaving a stale
/// temp for the next server-start sweep.
pub(super) struct RenderTempGuard {
    temp: PathBuf,
    copy_temp: PathBuf,
}

impl RenderTempGuard {
    pub(super) fn new(output: &std::path::Path, id: u64) -> Self {
        Self {
            temp: partial_path(output, id),
            copy_temp: copy_path(output, id),
        }
    }
}

impl Drop for RenderTempGuard {
    fn drop(&mut self) {
        for path in [&self.temp, &self.copy_temp] {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => log::line(&format!(
                    "job queue: could not remove render temp {}: {error}",
                    path.display()
                )),
            }
        }
    }
}

/// The seam between the queue and the renderer. A test runner replaces this so
/// FIFO/cancel/recovery can be tested without ffmpeg or media.
pub(crate) type JobRunner = dyn Fn(
        &JobStore,
        &JobRecord,
        &AtomicBool,
        &mut dyn FnMut(u64, u64),
    ) -> Result<Option<PathBuf>, JobRunError>
    + Send
    + Sync;

/// The number of output frames a snapshot should produce.
pub(crate) fn total_frames(project: &Project) -> u64 {
    let Some(fps) = project.fps else {
        return 0;
    };
    let seconds = secs_f64(&project.timeline.end());
    let rate = secs_f64(&fps);
    (seconds * rate).round().max(0.0) as u64
}

/// Map the narrow job DTO onto the CLI's export knobs.
pub(crate) fn export_options(export: &JobExport) -> ExportOptions {
    ExportOptions {
        preset: Some(match export.preset {
            nle_core::jobs::ExportPreset::Preview => QualityPreset::Preview,
            nle_core::jobs::ExportPreset::Balanced => QualityPreset::Balanced,
            nle_core::jobs::ExportPreset::Max => QualityPreset::Max,
        }),
        crf: export.crf,
        encoder_preset: export.encoder_preset.clone(),
        ..Default::default()
    }
}

/// Render one job from its snapshot. Writes a hidden temp file, then
/// publishes it without replacing an existing output, and removes it on every
/// failure — including cancellation and a panic unwind.
pub(crate) fn run_export_job(
    store: &JobStore,
    job: &JobRecord,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Option<PathBuf>, JobRunError> {
    let mut project = store
        .load_snapshot(job)
        .map_err(|e| JobRunError::Failed(e.to_string()))?;
    project
        .select_sequence(job.sequence)
        .map_err(|e| JobRunError::Failed(e.to_string()))?;
    let total = total_frames(&project);
    let options = export_options(&job.export);
    let temp = partial_path(&job.output, job.id);
    let copy_temp = copy_path(&job.output, job.id);
    let _cleanup = RenderTempGuard::new(&job.output, job.id);
    if let Some(parent) = temp.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(JobRunError::Failed(format!(
            "create {}: {e}",
            parent.display()
        )));
    }
    let spec = options.spec(&temp);
    let fps = project.fps.unwrap_or_else(|| Seconds::from_integer(30));
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut last_done = 0u64;
    let mut report = |seconds: f64| {
        if last.elapsed() < Duration::from_millis(250) {
            return;
        }
        last = Instant::now();
        let done = ((seconds * secs_f64(&fps)).round().max(0.0) as u64)
            .min(total)
            .max(last_done);
        last_done = done;
        progress(done, total);
    };
    let result = nle_ffmpeg::export_quiet_progress_cancel(&project, &spec, &mut report, cancel);
    let (used, result) = match result {
        Err(nle_ffmpeg::graph::ExportError::Ffmpeg(FfmpegError::Cancelled)) => {
            return Err(JobRunError::Cancelled);
        }
        Err(e) if spec.encoder.is_hardware() => {
            log::line(&format!("job #{} hardware export failed: {e}", job.id));
            let cpu = options.cpu_fallback(&spec);
            let retry =
                nle_ffmpeg::export_quiet_progress_cancel(&project, &cpu, &mut report, cancel);
            (cpu.encoder, retry)
        }
        Ok(plan) => (spec.encoder, Ok(plan)),
        Err(e) => (spec.encoder, Err(e)),
    };
    let plan = match result {
        Ok(plan) => plan,
        Err(e) => {
            return match e {
                nle_ffmpeg::graph::ExportError::Ffmpeg(FfmpegError::Cancelled) => {
                    Err(JobRunError::Cancelled)
                }
                other => Err(JobRunError::Failed(other.to_string())),
            };
        }
    };
    // A broken concat can report the planned frame count yet carry a PTS gap
    // (the Kumquat 9:16 keyed crop). Refuse the output rather than publish a
    // file the report describes as valid.
    if let Some(actual) = nle_ffmpeg::frame_count(&temp)
        && (actual - plan.frames).abs() > 1
    {
        return Err(JobRunError::Failed(format!(
            "render produced {actual} frames, planned {} (tolerance one frame)",
            plan.frames
        )));
    }
    let frame = secs_f64(&plan.fps);
    if frame > 0.0
        && let Some(gap) = nle_ffmpeg::max_pts_gap(&temp)
        && gap > (1.5 / frame)
    {
        return Err(JobRunError::Failed(format!(
            "render has a {gap:.3} s PTS gap (limit {:.3} s)",
            1.5 / frame
        )));
    }
    // Cancellation may have been requested between the child's exit and the
    // publish: still honour it, and never publish a file after a cancel.
    if cancel.load(Ordering::Relaxed) {
        return Err(JobRunError::Cancelled);
    }
    publish_job_output(&temp, &copy_temp, &job.output, cancel)?;
    let frames = nle_ffmpeg::frame_count(&job.output).unwrap_or(total as i64);
    let report_path = RenderReport::sidecar_path(&job.output);
    let built = match RenderReport::try_build(
        &project,
        &job.output,
        frames,
        Some(used.label().to_string()),
    ) {
        Ok(report) => report,
        Err(e) => {
            log::line(&format!("job #{} report not written: {e}", job.id));
            return Ok(None);
        }
    };
    match built.save(&report_path) {
        Ok(()) => Ok(Some(report_path)),
        Err(e) => {
            // The deliverable is complete; a report failure is logged as a
            // warning, not a reason to throw the render away.
            log::line(&format!("job #{} report not written: {e}", job.id));
            Ok(None)
        }
    }
}
