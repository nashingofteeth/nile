//! Graph compiler: video track segments → one `filter_complex` graph.
//!
//! The model IS the segment list now — there's no gap synthesis or
//! position math: each segment becomes two filter chains (video+audio),
//! normalized to the project's output settings, then concatenated.
//!
//! ```text
//! [0:v]trim=start=2:duration=3,setpts=PTS-STARTPTS,scale=…,fps=…[v0]
//! [0:a]atrim=start=2:duration=3,asetpts=PTS-STARTPTS,aformat=…[a0]
//! color=…:d=2[v1]           ← gap → black
//! anullsrc…[a1]             ← gap → silence
//! [v0][v1]concat=n=2:v=1:a=0[vout]
//! [a0][a1]concat=n=2:v=0:a=1[aout]
//! ```

use std::path::{Path, PathBuf};

use nle_core::timeline::Segment;
use nle_core::{Project, Seconds};
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::paths::local_path_arg;
use crate::trim::{
    Encoder, FfmpegError, device_args, run_ffmpeg_opt, run_ffmpeg_progress,
    run_ffmpeg_progress_cancel, video_encode_args,
};

mod effects;
mod filter;
mod keyed;
mod track;
#[cfg(test)]
use filter::audio_post_chain;
use filter::secs_f64;
pub use filter::{AUDIO_LAYOUT, AUDIO_RATE, LOUDNORM_FILTER, audio_post_filter};
#[cfg(test)]
use keyed::{move_expr, window_pixels};
use track::{compile_multi_track, compile_single_video};

/// Why a project could not be compiled into a filter graph.
#[derive(Debug, Error)]
pub enum CompileError {
    /// The timeline holds no segments at all.
    #[error("timeline is empty — add clips first")]
    Empty,
    /// The sequence has no frame rate yet; a clip (or `sequence add --fps`)
    /// has not supplied one.
    #[error("no frame rate set — add a clip first")]
    NoFps,
    /// The sequence has no output canvas yet; a clip (or
    /// `sequence add --width/--height`) has not supplied one.
    #[error("no output size set — add a clip first")]
    NoSize,
    /// The project has no video track to render.
    #[error("no video track in timeline")]
    NoVideoTrack,
    /// Every video track is muted, so there is nothing to composite.
    #[error("every video track is muted — nothing to export")]
    AllMuted,
    /// A clip references an asset id that is not in the media pool.
    #[error("asset #{0} is referenced by the timeline but missing from the media pool")]
    MissingAsset(u32),
    /// A transition is present but the simple concat path cannot express it.
    #[error("a transition must render through the multi-track path")]
    Transition,
    /// A transition was placed on an audio track.
    #[error("a transition is on an audio track — transitions are video-only")]
    TransitionOnAudioTrack,
    /// A percentage crop/scale/offset needs the asset's picture size, which is unknown.
    #[error("asset #{0} has no picture size — cannot resolve a percentage crop")]
    MissingGeometry(u32),
    /// A keyframed crop shares its clip with another effect.
    #[error("a keyframed crop must be the only effect on its clip")]
    KeyedCropEffects,
    /// A keyframed crop sits inside a transition boundary.
    #[error("a keyframed crop can't render inside a transition")]
    KeyedCropTransition,
}

/// Why an export could not start, write its filter script, or finish.
#[derive(Debug, Error)]
pub enum ExportError {
    /// The project could not be compiled into a graph.
    #[error(transparent)]
    Compile(#[from] CompileError),
    /// The temporary filter script could not be written.
    #[error("could not write filter script: {0}")]
    Script(#[from] std::io::Error),
    /// The ffmpeg process failed, was cancelled, or could not spawn.
    #[error(transparent)]
    Ffmpeg(#[from] FfmpegError),
}

/// A compiled, ready-to-run export.
pub struct ExportPlan {
    /// Distinct input files, in the order their `-i` args must appear.
    pub inputs: Vec<PathBuf>,
    /// The full filter_complex text (for logging/tests).
    pub graph: String,
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Output frame rate, as an exact rational.
    pub fps: Seconds,
    /// Total output frames.
    pub frames: i64,
    /// Exact total duration (sum of segment durations).
    pub duration: Seconds,
}

/// Translate the project's tracks into an ffmpeg graph. A single video
/// track with no separate audio uses the classic concat path (byte-for-
/// byte unchanged); anything else composites video tracks (`overlay`) and
/// mixes audio (`amix`).
pub fn compile_export(project: &Project) -> Result<ExportPlan, CompileError> {
    // The fast path (one video track, no audio) ignores the mute flag, so a
    // muted sole video track exported as if unmuted. There is no video to
    // render either way: say so.
    if project.timeline.video_tracks().all(|t| t.muted) {
        return Err(CompileError::AllMuted);
    }
    let video_count = project.timeline.video_tracks().count();
    let audio_count = project.timeline.audio_tracks().count();
    // The classic path is byte-identical only for the simple case — and it
    // can't express a transition at all, so those fall through.
    let has_transition = project.timeline.tracks.iter().any(|t| {
        t.segments
            .iter()
            .any(|s| matches!(s, Segment::Transition(_)))
    });
    if video_count <= 1 && audio_count == 0 && !has_transition {
        return compile_single_video(project);
    }
    compile_multi_track(project)
}

/// Hardware encoders can't sit directly after a software filter graph —
/// route [vout] through hw surfaces first. Returns (graph, video label).
/// The leading `;` closes the previous (audio-concat) chain.
fn apply_encoder_tail(
    graph: String,
    encoder: Encoder,
    vout: &'static str,
) -> (String, &'static str) {
    let mut graph = graph;
    let vmap = match encoder {
        Encoder::Cpu | Encoder::X265 | Encoder::SvtAv1 => vout,
        Encoder::Vaapi => {
            graph.push_str(&format!(";\n[{vout}]format=nv12,hwupload[venc]\n"));
            "venc"
        }
        Encoder::Qsv => {
            graph.push_str(&format!(
                ";\n[{vout}]format=nv12,hwupload=extra_hw_frames=64[venc]\n"
            ));
            "venc"
        }
        Encoder::VideoToolbox => {
            // VT ingests software frames, but only nv12/yuv420p. Pin the
            // format so an RGBA or 10-bit tail can't fail at encoder init.
            graph.push_str(&format!(";\n[{vout}]format=yuv420p[venc]\n"));
            "venc"
        }
    };
    (graph, vmap)
}

/// Trim the graph's final video/audio output to a time range. Used by the
/// segment scheduler when a chunk must include a whole transition around its
/// output slice.
fn apply_output_range(
    mut graph: String,
    offset: Seconds,
    duration: Seconds,
) -> (String, &'static str, &'static str) {
    let start = secs_f64(&offset);
    let duration = secs_f64(&duration);
    graph.push_str(&format!(
        ";\n[vout]trim=start={start}:duration={duration},setpts=PTS-STARTPTS[vout_range]\n"
    ));
    graph.push_str(&format!(
        ";\n[aout]atrim=start={start}:duration={duration},asetpts=PTS-STARTPTS[aout_range]\n"
    ));
    (graph, "vout_range", "aout_range")
}

/// Audio codec for the output. Scheduler chunks use PCM so independent
/// chunks concatenate without codec-header/priming gaps; the final mux
/// encodes AAC once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    /// AAC-LC — the final deliverable's audio.
    Aac,
    /// Interleaved PCM — scheduler chunks that must concatenate losslessly.
    Pcm,
}

/// Export settings beyond what the graph compiler decides.
#[derive(Debug, Clone)]
pub struct ExportSpec {
    /// Destination file, passed after `--`.
    pub output: PathBuf,
    /// Video encode engine.
    pub encoder: Encoder,
    /// Constant-rate factor for X264/X265/AV1 encoders.
    pub crf: u8,
    /// Encoder preset name (`medium`, `fast`, …).
    pub preset: String,
    /// Target bitrate for hardware encoders that do not take `-crf`.
    pub bitrate: String,
    /// Audio codec for this output.
    pub audio: AudioCodec,
}

/// Compile the graph and run the export. Returns the plan on success.
pub fn export(project: &Project, spec: &ExportSpec) -> Result<ExportPlan, ExportError> {
    run_export(project, spec, true, None, None, None)
}

/// [`export`] for a caller whose stderr is a terminal UI: ffmpeg's chatter
/// (and our own `$ ffmpeg …` line) is swallowed rather than painted over the
/// screen. A failure still carries ffmpeg's reason.
pub fn export_quiet(project: &Project, spec: &ExportSpec) -> Result<ExportPlan, ExportError> {
    run_export(project, spec, false, None, None, None)
}

/// Render only the project's mixed audio to `output`. The video branch is
/// attached to a null sink so the filter graph is complete, but no video is
/// encoded; this is the continuous audio master used by the monitor to avoid
/// mpv reinitialising its audio chain at every EDL source switch.
pub fn export_audio_quiet(project: &Project, output: &Path) -> Result<ExportPlan, ExportError> {
    let plan = compile_export(project)?;
    let mut graph = plan.graph.clone();
    graph.push_str(";\n[vout]nullsink\n");
    let script = NamedTempFile::new()?;
    std::fs::write(script.path(), &graph)?;

    let mut args: Vec<String> = vec!["-y".into()];
    for path in &plan.inputs {
        args.push("-i".into());
        args.push(path.display().to_string());
    }
    args.push("-/filter_complex".into());
    args.push(script.path().display().to_string());
    args.push("-map".into());
    args.push("[aout]".into());
    args.push("-c:a".into());
    args.push("aac".into());
    args.push("-b:a".into());
    args.push("192k".into());
    args.push("-vn".into());
    args.push("--".into());
    args.push(local_path_arg(output));
    run_ffmpeg_opt(&args, false)?;
    Ok(plan)
}

/// [`export_quiet`] reporting the output position (seconds) as it renders —
/// the monitor turns this into the proxy progress in its status row.
pub fn export_quiet_progress(
    project: &Project,
    spec: &ExportSpec,
    progress: &mut dyn FnMut(f64),
) -> Result<ExportPlan, ExportError> {
    run_export(project, spec, false, Some(progress), None, None)
}

/// [`export_quiet_progress`] with a cancellation flag. The child is killed on
/// the caller's thread, so when this returns `FfmpegError::Cancelled` no
/// ffmpeg process is still writing the output: the caller can delete it.
pub fn export_quiet_progress_cancel(
    project: &Project,
    spec: &ExportSpec,
    progress: &mut dyn FnMut(f64),
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ExportPlan, ExportError> {
    run_export(project, spec, false, Some(progress), None, Some(cancel))
}

/// Render only `[offset, offset + duration)` of a project (a scheduler chunk).
/// The project must already be sliced to a window that contains this range
/// plus any transition overlap.
pub fn export_range_quiet(
    project: &Project,
    spec: &ExportSpec,
    offset: Seconds,
    duration: Seconds,
) -> Result<ExportPlan, ExportError> {
    run_export(project, spec, false, None, Some((offset, duration)), None)
}

fn is_mp4(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("mp4" | "mov" | "m4v")
    )
}

fn run_export(
    project: &Project,
    spec: &ExportSpec,
    echo: bool,
    mut progress: Option<&mut dyn FnMut(f64)>,
    range: Option<(Seconds, Seconds)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ExportPlan, ExportError> {
    let plan = compile_export(project)?;
    let (graph, vout, aout) = match range {
        Some((offset, duration)) => apply_output_range(plan.graph.clone(), offset, duration),
        None => (plan.graph.clone(), "vout", "aout"),
    };
    let (graph, vmap) = apply_encoder_tail(graph, spec.encoder, vout);

    // Long graphs exceed argv limits — pass via `-/filter_complex`, the
    // ffmpeg 9 file-read syntax (ffmpeg ≤8 used -filter_complex_script,
    // which was removed).
    let script = NamedTempFile::new()?;
    std::fs::write(script.path(), &graph)?;

    let mut args: Vec<String> = vec!["-y".into()];
    // export decodes in software (filters want sw frames)
    args.extend(device_args(spec.encoder, false));
    for path in &plan.inputs {
        args.push("-i".into());
        args.push(path.display().to_string());
    }
    args.push("-/filter_complex".into());
    args.push(script.path().display().to_string());
    args.push("-map".into());
    args.push(format!("[{vmap}]"));
    args.push("-map".into());
    args.push(format!("[{aout}]"));
    args.extend(video_encode_args(
        spec.encoder,
        spec.crf,
        &spec.preset,
        &spec.bitrate,
    ));
    match spec.audio {
        AudioCodec::Aac => {
            args.push("-c:a".into());
            args.push("aac".into());
            args.push("-b:a".into());
            args.push("192k".into());
        }
        AudioCodec::Pcm => {
            args.push("-c:a".into());
            args.push("pcm_s16le".into());
        }
    }
    if is_mp4(&spec.output) {
        args.push("-movflags".into());
        args.push("+faststart".into());
    }
    // `--` ends option parsing (protects outputs named like options); the
    // helper keeps a protocol-like relative name (`a:b.mp4`) a file too.
    args.push("--".into());
    args.push(local_path_arg(&spec.output));

    if echo {
        eprintln!("$ ffmpeg {}", args.join(" "));
    }
    if let Some(cb) = progress.as_mut() {
        match cancel {
            Some(cancel) => run_ffmpeg_progress_cancel(&args, echo, &mut **cb, cancel)
                .map_err(explain_old_ffmpeg)?,
            None => run_ffmpeg_progress(&args, echo, &mut **cb).map_err(explain_old_ffmpeg)?,
        }
    } else {
        run_ffmpeg_opt(&args, echo).map_err(explain_old_ffmpeg)?;
    }
    Ok(plan) // script deleted on drop, after ffmpeg is done
}

/// ffmpeg before 9 does not know `-/filter_complex`, and its own error is
/// just "Unrecognized option" — which says nothing about what to upgrade.
/// Ubuntu 24.04's ffmpeg 6.1 is exactly this case.
fn explain_old_ffmpeg(e: FfmpegError) -> FfmpegError {
    match e {
        FfmpegError::Failed { status, tail }
            if tail.contains("Unrecognized option '/filter_complex'") =>
        {
            FfmpegError::Failed {
                status,
                tail: format!(
                    "{tail}\nnote: nile needs ffmpeg 9 or newer \
                     (the filter graph is passed with -/filter_complex)"
                ),
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests;
