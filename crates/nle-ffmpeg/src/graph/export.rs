//! Export plumbing: compile, write the filter script, run ffmpeg.
//!
//! The filter graph is passed with `-/filter_complex` (ffmpeg 9's file-read
//! syntax) because a long graph exceeds argv limits. Hardware encoders get a
//! tail that routes `[vout]` through hw surfaces, and an output range wraps
//! the final labels for the scheduler's chunk renders.

use std::path::{Path, PathBuf};

use nle_core::{Project, Seconds};
use tempfile::NamedTempFile;

use crate::paths::local_path_arg;
use crate::trim::{
    Encoder, FfmpegError, device_args, run_ffmpeg_opt, run_ffmpeg_progress,
    run_ffmpeg_progress_cancel, video_encode_args,
};

use super::filter::secs_f64;
use super::normalize::{measure_normalize_gain, measure_normalize_gain_with};
use super::{
    CompileError, ExportError, ExportPlan, TextPayload, compile_audio_only,
    compile_export_with_quality,
};

/// Hardware encoders can't sit directly after a software filter graph —
/// route [vout] through hw surfaces first. Returns (graph, video label).
/// The leading `;` closes the previous (audio-concat) chain.
pub(super) fn apply_encoder_tail(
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
    /// Explicit static pre-gain in dB, applied through a true-peak limiter
    /// instead of dynamic normalization. `None` follows `audio.normalize`.
    pub gain_db: Option<f64>,
    /// Preview quality: the keyed crop renders at 1x the source instead of the
    /// export's 2x supersample, and previews skip the programme-wide normalize
    /// measurement (`should_measure_normalize`). Proxies, the stream and
    /// stills set this; a deliverable (including baked OTIO media) never does.
    /// Input seeking is orthogonal: see [`ExportSpec::seek`].
    pub preview: bool,
    /// Input seeking: seek each input to its earliest source time (`-ss`
    /// before `-i` with `-copyts`) instead of decoding from zero. Independent
    /// of [`ExportSpec::preview`]: previews and baked spans seek while a plain
    /// deliverable keeps full inputs as before.
    pub seek: bool,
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
    require_utf8_output(output)?;
    // Measure once for a constant master; without it `loudnorm` would pump on
    // quiet speech and the monitor would hear the level move. Audio-only keeps
    // the keyed-crop video work out of the master entirely.
    let gain = measure_normalize_gain(project).map_err(CompileError::from)?;
    let plan = compile_audio_only(project, gain)?;
    require_utf8_inputs(&plan)?;
    let mut graph = plan.graph.clone();
    graph.push_str(";\n[vout]nullsink\n");
    let script = NamedTempFile::new()?;
    std::fs::write(script.path(), &graph)?;

    let args = audio_master_args(&plan, script.path(), output);
    run_ffmpeg_opt(&args, false)?;
    Ok(plan)
}

/// A graph with text placeholders replaced, plus the temp text files that
/// must stay alive while ffmpeg runs.
struct Materialized {
    graph: String,
    _files: Vec<NamedTempFile>,
}

/// Write each text payload to a temp file and substitute its token and the
/// font token with escaped real paths.
fn materialize_text(graph: &str, payloads: &[TextPayload]) -> Result<Materialized, ExportError> {
    let mut replacements: Vec<(String, String)> = Vec::with_capacity(payloads.len() * 2);
    let mut files = Vec::with_capacity(payloads.len());
    for payload in payloads {
        let file = NamedTempFile::new()?;
        std::fs::write(file.path(), &payload.text)?;
        let path = file.path().to_string_lossy().into_owned();
        replacements.push((payload.text_token.clone(), super::text::filter_value(&path)));
        replacements.push((
            payload.font_token.clone(),
            super::text::filter_value(&payload.font),
        ));
        files.push(file);
    }
    Ok(Materialized {
        graph: replace_tokens_once(graph, &replacements),
        _files: files,
    })
}

/// One left-to-right pass over `graph`: a token at the current position is
/// replaced with its escaped value, and the value is **never rescanned** —
/// a user-chosen font path that literally spells another token stays
/// literal instead of being substituted/corrupted by a later payload.
fn replace_tokens_once(graph: &str, replacements: &[(String, String)]) -> String {
    let mut out = String::with_capacity(graph.len());
    let mut rest = graph;
    while !rest.is_empty() {
        if let Some((token, value)) = replacements
            .iter()
            .find(|(token, _)| rest.starts_with(token.as_str()))
        {
            out.push_str(value);
            rest = &rest[token.len()..];
        } else {
            let ch = rest.chars().next().expect("rest is non-empty");
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

/// One composite frame compiled down to its graph and output argv.
///
/// The decide/apply split lets tests assert the one-frame trim range and the
/// input seeks without spawning ffmpeg.
pub(super) struct StillCommand {
    pub(super) plan: ExportPlan,
    pub(super) graph: String,
    pub(super) vout: &'static str,
}

/// Decide the filter graph for the single frame starting at `at`. The audio
/// branch is a nullsink so the graph stays complete without encoding sound.
pub(super) fn still_command(
    project: &Project,
    at: Seconds,
    preview: bool,
) -> Result<StillCommand, ExportError> {
    // Flatten first so the child settings still match the root during the
    // resolver's compatibility check; then clear the post on the flat view.
    let mut p = super::flattened_project(project)
        .map_err(CompileError::from)?
        .into_owned();
    // A still is silent and discarded its audio branch: clear the whole post,
    // matching `still_hash`, rather than only normalize.
    p.audio = nle_core::AudioSettings::default();
    let plan = compile_export_with_quality(&p, None, preview)?;
    let fps = project.fps.ok_or(CompileError::NoFps)?;
    let frame = Seconds::new(*fps.denom(), *fps.numer());
    let (mut graph, vout, aout) = apply_output_range(plan.graph.clone(), at, frame);
    graph.push_str(&format!(";\n[{aout}]anullsink\n"));
    Ok(StillCommand { plan, graph, vout })
}

/// Apply a [`StillCommand`]: ffmpeg argv for one image at `output`.
pub(super) fn still_args(command: &StillCommand, script: &Path, output: &Path) -> Vec<String> {
    let mut args: Vec<String> = vec!["-y".into()];
    input_args(&mut args, &command.plan, true);
    args.push("-/filter_complex".into());
    args.push(script.display().to_string());
    args.push("-map".into());
    args.push(format!("[{}]", command.vout));
    args.push("-frames:v".into());
    args.push("1".into());
    args.push("-update".into());
    args.push("1".into());
    args.push("-an".into());
    args.push("--".into());
    args.push(local_path_arg(output));
    args
}

fn still_frame_quiet(
    project: &Project,
    at: Seconds,
    output: &Path,
    preview: bool,
) -> Result<ExportPlan, ExportError> {
    require_utf8_output(output)?;
    let command = still_command(project, at, preview)?;
    require_utf8_inputs(&command.plan)?;
    let materialized = materialize_text(&command.graph, &command.plan.texts)?;
    let script = NamedTempFile::new()?;
    std::fs::write(script.path(), &materialized.graph)?;
    let args = still_args(&command, script.path(), output);
    run_ffmpeg_opt(&args, false)?;
    Ok(command.plan)
}

/// Render one composite frame at `at` to `output` (a PNG). Preview quality,
/// no audio measurement: this is the instant picture while a window proxy
/// renders. The audio branch is a nullsink so the graph is complete.
pub fn still_quiet(
    project: &Project,
    at: Seconds,
    output: &Path,
) -> Result<ExportPlan, ExportError> {
    still_frame_quiet(project, at, output, true)
}

/// Render one composite frame at `at` to an image, using the deliverable
/// graph (2x keyed crops) rather than preview quality. Used by `nile still`.
pub fn still_export_quiet(
    project: &Project,
    at: Seconds,
    output: &Path,
) -> Result<ExportPlan, ExportError> {
    still_frame_quiet(project, at, output, false)
}

/// The audio-master argv: every `-i` guarded by [`local_path_arg`], the
/// positional output behind `--`. Split out so the monitor's render (which no
/// export test exercises when the project has no audio track) is pinned.
fn audio_master_args(plan: &ExportPlan, script: &Path, output: &Path) -> Vec<String> {
    let mut args: Vec<String> = vec!["-y".into()];
    // Seek each input to its in-point like a preview render: a master at 25 min
    // into an 83 min source otherwise decodes the whole file first.
    input_args(&mut args, plan, true);
    args.push("-/filter_complex".into());
    args.push(script.display().to_string());
    args.push("-map".into());
    args.push("[aout]".into());
    args.push("-c:a".into());
    args.push("aac".into());
    args.push("-b:a".into());
    args.push("192k".into());
    args.push("-vn".into());
    args.push("--".into());
    args.push(local_path_arg(output));
    args
}

/// [`export_quiet`] reporting the output position (seconds) as it renders —
/// the monitor turns this into the proxy progress in its status row. The
/// timeline is monotonic: a static normalize measurement gets the first ten
/// percent of the programme, then the encode fills the rest.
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

fn container_args(output: &std::path::Path) -> Vec<String> {
    if output.to_string_lossy().starts_with("tcp://") {
        // A URL has no extension for ffmpeg to infer a muxer from; the live
        // preview stream is always MPEG-TS.
        return vec!["-f".into(), "mpegts".into()];
    }
    if is_mp4(output) {
        return vec!["-movflags".into(), "+faststart".into()];
    }
    Vec::new()
}

fn is_mp4(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("mp4" | "mov" | "m4v")
    )
}

/// The `-i` args for a plan. A seeking render (`seek`, chosen by callers from
/// [`ExportSpec::seek`]) seeks each input to its earliest source time (`-ss`
/// before `-i`) and keeps original timestamps (`-copyts`) so the graph's
/// absolute `trim`/`atrim` starts still match. Without this a window at 25 min
/// into a source decodes the whole file first; a plain deliverable keeps the
/// full-input argv.
pub(super) fn input_args(args: &mut Vec<String>, plan: &ExportPlan, seek: bool) {
    if seek
        && plan
            .input_starts
            .iter()
            .any(|s| *s > Seconds::from_integer(0))
    {
        args.push("-copyts".into());
    }
    for ((path, start), image) in plan
        .inputs
        .iter()
        .zip(&plan.input_starts)
        .zip(&plan.input_images)
    {
        if *image {
            // A still has no timeline: loop it so `trim` can span the clip,
            // at the sequence's own rate. The image2 default (25) resampled to
            // a 30 fps sequence gains a frame at every planner split, so a
            // long still with an in-blend exported 1-5 frames past the model.
            args.push("-loop".into());
            args.push("1".into());
            args.push("-framerate".into());
            args.push(format!("{}/{}", plan.fps.numer(), plan.fps.denom()));
        } else if seek && *start > Seconds::from_integer(0) {
            args.push("-ss".into());
            args.push(nle_core::format_seconds(start));
        }
        args.push("-i".into());
        args.push(local_path_arg(path));
    }
}

/// Deliverables measure the programme once for the static normalize gain;
/// previews (proxy windows, the stream, stills) never do because the
/// measurement decodes the whole programme and a preview needs no
/// programme-wide gain. Deliverable/job callers pass their progress callback
/// and cancel flag through to the measurement child so it reports liveness
/// and stops promptly instead of blocking the job worker.
fn should_measure_normalize(spec: &ExportSpec) -> bool {
    !spec.preview
}

fn static_gain(
    spec: &ExportSpec,
    project: &Project,
    progress: Option<&mut dyn FnMut(f64)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Option<f64>, CompileError> {
    if let Some(gain) = spec.gain_db {
        return Ok(Some(gain));
    }
    if !should_measure_normalize(spec) {
        return Ok(None);
    }
    let measured = match (progress, cancel) {
        (None, None) => measure_normalize_gain(project),
        (progress, cancel) => measure_normalize_gain_with(project, progress, cancel),
    };
    measured.map_err(CompileError::from)
}

/// Fraction of the programme's output timeline reserved for the static
/// normalize measurement pass so measurement->encode progress never regresses.
const MEASURE_FRACTION: f64 = 0.1;

/// Maps raw ffmpeg output seconds from the measurement and encode phases onto
/// one non-decreasing output-seconds timeline. Measurement is compressed into
/// `[0, MEASURE_FRACTION]`; encoding fills `[MEASURE_FRACTION, 1]` when a
/// measurement emitted progress (otherwise encoding keeps the whole range).
/// Clamping and `last` also absorb copyts timestamps beyond the end and any
/// decreasing ffmpeg poll.
struct PhasedProgress<'a> {
    callback: &'a mut dyn FnMut(f64),
    duration: f64,
    offset: f64,
    scale: f64,
    last: f64,
}

impl<'a> PhasedProgress<'a> {
    fn new(callback: &'a mut dyn FnMut(f64), duration: f64) -> Self {
        Self {
            callback,
            duration,
            offset: 0.0,
            scale: 1.0,
            last: 0.0,
        }
    }

    fn begin_measurement(&mut self) {
        self.offset = 0.0;
        self.scale = if self.duration > 0.0 {
            MEASURE_FRACTION
        } else {
            1.0
        };
    }

    fn begin_encode(&mut self, measured: bool) {
        if measured && self.duration > 0.0 {
            self.offset = self.duration * MEASURE_FRACTION;
            self.scale = 1.0 - MEASURE_FRACTION;
        } else {
            self.offset = 0.0;
            self.scale = 1.0;
        }
    }

    fn emit(&mut self, seconds: f64) {
        let mapped = if self.duration > 0.0 {
            let clamped = seconds.clamp(0.0, self.duration);
            self.offset + clamped * self.scale
        } else {
            seconds
        };
        let value = mapped.max(self.last);
        self.last = value;
        (self.callback)(value);
    }
}

/// The deliverable/preview argv for one compiled graph. Split out so the `--`
/// option terminator before the positional output is pinned by argv tests.
fn export_args(
    plan: &ExportPlan,
    spec: &ExportSpec,
    script: &Path,
    vmap: &str,
    aout: &str,
) -> Vec<String> {
    let mut args: Vec<String> = vec!["-y".into()];
    // export decodes in software (filters want sw frames)
    args.extend(device_args(spec.encoder, false));
    input_args(&mut args, plan, spec.seek);
    args.push("-/filter_complex".into());
    args.push(script.display().to_string());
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
    args.extend(container_args(&spec.output));
    // `--` ends option parsing (protects outputs named like options); the
    // helper keeps a protocol-like relative name (`a:b.mp4`) a file too.
    args.push("--".into());
    args.push(local_path_arg(&spec.output));
    args
}

/// `local_path_arg` renders through `Path::display`, so a non-UTF-8 output
/// would silently become U+FFFD bytes. Refuse before any graph work or spawn.
fn require_utf8_output(output: &Path) -> Result<(), ExportError> {
    if output.to_str().is_some() {
        Ok(())
    } else {
        Err(ExportError::NonUtf8Output(output.to_path_buf()))
    }
}

/// `input_args` renders each input through `local_path_arg`, which is lossy
/// for non-UTF-8 bytes. Refuse after planning and before script creation or spawn.
fn require_utf8_inputs(plan: &ExportPlan) -> Result<(), ExportError> {
    if let Some(path) = plan.inputs.iter().find(|path| path.to_str().is_none()) {
        return Err(ExportError::NonUtf8Input(path.clone()));
    }
    Ok(())
}

fn run_export(
    project: &Project,
    spec: &ExportSpec,
    echo: bool,
    progress: Option<&mut dyn FnMut(f64)>,
    range: Option<(Seconds, Seconds)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ExportPlan, ExportError> {
    require_utf8_output(&spec.output)?;
    let duration = secs_f64(&project.timeline.end()).max(0.0);
    let mut phased = progress.map(|callback| PhasedProgress::new(callback, duration));
    let mut measured = false;
    // The explicit `--gain-db` wins; otherwise measure the programme once and
    // bake that one gain in, so a quiet mix does not pump. A failed
    // measurement falls back to the dynamic `loudnorm` path.
    let gain = if let Some(phased) = phased.as_mut() {
        if spec.gain_db.is_none() && should_measure_normalize(spec) {
            phased.begin_measurement();
            let mut measurement = |seconds: f64| {
                measured = true;
                phased.emit(seconds);
            };
            static_gain(spec, project, Some(&mut measurement), cancel)?
        } else {
            static_gain(spec, project, None, cancel)?
        }
    } else {
        static_gain(spec, project, None, cancel)?
    };
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(ExportError::Ffmpeg(FfmpegError::Cancelled));
    }
    let plan = compile_export_with_quality(project, gain, spec.preview)?;
    require_utf8_inputs(&plan)?;
    let (graph, vout, aout) = match range {
        Some((offset, duration)) => apply_output_range(plan.graph.clone(), offset, duration),
        None => (plan.graph.clone(), "vout", "aout"),
    };
    let (graph, vmap) = apply_encoder_tail(graph, spec.encoder, vout);
    // Text payloads become temp files and their tokens real escaped paths;
    // the guard keeps the files alive until ffmpeg exits.
    let materialized = materialize_text(&graph, &plan.texts)?;
    let graph = materialized.graph;

    // Long graphs exceed argv limits — pass via `-/filter_complex`, the
    // ffmpeg 9 file-read syntax (ffmpeg ≤8 used -filter_complex_script,
    // which was removed).
    let script = NamedTempFile::new()?;
    std::fs::write(script.path(), &graph)?;
    let args = export_args(&plan, spec, script.path(), vmap, aout);

    if echo {
        eprintln!("$ ffmpeg {}", args.join(" "));
    }
    if let Some(phased) = phased.as_mut() {
        phased.begin_encode(measured);
        let mut encode = |seconds: f64| phased.emit(seconds);
        match cancel {
            Some(cancel) => run_ffmpeg_progress_cancel(&args, echo, &mut encode, cancel)
                .map_err(explain_old_ffmpeg)?,
            None => run_ffmpeg_progress(&args, echo, &mut encode).map_err(explain_old_ffmpeg)?,
        }
    } else {
        run_ffmpeg_opt(&args, echo).map_err(explain_old_ffmpeg)?;
    }
    Ok(plan) // script deleted on drop, after ffmpeg is done
}

/// ffmpeg before 9 does not know `-/filter_complex`, and its own error is
/// just "Unrecognized option" — which says nothing about what to upgrade.
/// Ubuntu 24.04's ffmpeg 6.1 is exactly this case.
pub(super) fn explain_old_ffmpeg(e: FfmpegError) -> FfmpegError {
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
mod tests {
    use super::*;

    fn plan(inputs: &[&str]) -> ExportPlan {
        ExportPlan {
            inputs: inputs.iter().map(PathBuf::from).collect(),
            input_starts: vec![nle_core::Seconds::from_integer(0); inputs.len()],
            input_images: vec![false; inputs.len()],
            graph: String::new(),
            width: 320,
            height: 240,
            fps: Seconds::from_integer(30),
            frames: 60,
            duration: Seconds::from_integer(2),
            texts: Vec::new(),
        }
    }

    #[test]
    fn a_preview_never_measures_normalize() {
        let mut spec = ExportSpec {
            output: PathBuf::from("/tmp/out.mp4"),
            encoder: Encoder::Cpu,
            crf: 18,
            preset: "ultrafast".into(),
            bitrate: "8M".into(),
            audio: AudioCodec::Aac,
            gain_db: None,
            preview: true,
            seek: true,
        };
        assert!(!should_measure_normalize(&spec), "a preview skips it");
        spec.preview = false;
        assert!(should_measure_normalize(&spec), "a deliverable measures");
    }

    #[test]
    fn normalize_measurement_progress_does_not_regress_job_progress() {
        let total_frames = 300u64;
        let fps = 30.0;
        let duration = 10.0;
        let seen = {
            let mut seen = Vec::new();
            {
                let mut record = |seconds: f64| {
                    let done = (seconds * fps).round().max(0.0) as u64;
                    seen.push(done.min(total_frames));
                };
                let mut phased = PhasedProgress::new(&mut record, duration);
                phased.begin_measurement();
                for seconds in [0.0, 4.0, 8.0, 10.0] {
                    phased.emit(seconds);
                }
                phased.begin_encode(true);
                // Encode restarts near zero and copyts can overshoot the end.
                for seconds in [0.0, 1.0, 4.0, 10.0, 12.0, 2.0, 10.0] {
                    phased.emit(seconds);
                }
            }
            seen
        };
        assert!(!seen.is_empty());
        for pair in seen.windows(2) {
            assert!(
                pair[1] >= pair[0],
                "job progress regressed across measurement->encode: {seen:?}"
            );
        }
        assert_eq!(seen.last().copied(), Some(total_frames), "{seen:?}");
        assert!(
            seen[3] <= total_frames / 10,
            "measurement stays in the pre-export fraction: {seen:?}"
        );
    }

    #[test]
    fn seeking_is_independent_of_preview_quality() {
        let mut p = plan(&["/a.mp4", "/b.mp4"]);
        p.input_starts = vec![
            nle_core::Seconds::from_integer(0),
            nle_core::Seconds::new(15425, 10),
        ];
        let spec = |preview, seek| ExportSpec {
            output: PathBuf::from("/tmp/out.mp4"),
            encoder: Encoder::Cpu,
            crf: 18,
            preset: "ultrafast".into(),
            bitrate: "8M".into(),
            audio: AudioCodec::Aac,
            gain_db: None,
            preview,
            seek,
        };
        // A deliverable-quality bake still seeks its inputs.
        let bake = export_args(
            &p,
            &spec(false, true),
            Path::new("graph.txt"),
            "vout",
            "aout",
        );
        assert!(bake.windows(2).any(|w| w == ["-ss", "1542.5"]), "{bake:?}");
        assert!(bake.iter().any(|arg| arg == "-copyts"), "{bake:?}");
        // A non-seeking preview-quality render keeps full inputs.
        let preview = export_args(
            &p,
            &spec(true, false),
            Path::new("graph.txt"),
            "vout",
            "aout",
        );
        assert!(!preview.iter().any(|arg| arg == "-ss"), "{preview:?}");
        assert!(!preview.iter().any(|arg| arg == "-copyts"), "{preview:?}");
    }

    #[test]
    fn a_preview_seeks_each_input_but_a_deliverable_does_not() {
        let mut p = plan(&["/a.mp4", "/b.mp4"]);
        p.input_starts = vec![
            nle_core::Seconds::from_integer(0),
            nle_core::Seconds::new(15425, 10),
        ];
        let mut preview = Vec::new();
        input_args(&mut preview, &p, true);
        assert_eq!(
            preview,
            vec!["-copyts", "-i", "/a.mp4", "-ss", "1542.5", "-i", "/b.mp4"]
        );
        let mut deliverable = Vec::new();
        input_args(&mut deliverable, &p, false);
        assert_eq!(deliverable, vec!["-i", "/a.mp4", "-i", "/b.mp4"]);

        // A still loops at the sequence rate so a planner split cannot gain a
        // frame in the 25→30 resample.
        p.input_images = vec![false, true];
        let mut still = Vec::new();
        input_args(&mut still, &p, true);
        assert_eq!(
            still,
            vec![
                "-copyts",
                "-i",
                "/a.mp4",
                "-loop",
                "1",
                "-framerate",
                "30/1",
                "-i",
                "/b.mp4"
            ]
        );
    }

    #[test]
    fn the_stream_url_forces_mpegts() {
        assert_eq!(
            container_args(Path::new("tcp://127.0.0.1:1234?listen=1")),
            vec!["-f".to_string(), "mpegts".to_string()]
        );
        assert!(container_args(Path::new("out.mp4")).contains(&"-movflags".to_string()));
        assert!(container_args(Path::new("out.mkv")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_outputs_refuse_before_running() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let bad = PathBuf::from(OsStr::from_bytes(b"out-\xff.mp4"));
        let spec = ExportSpec {
            output: bad.clone(),
            encoder: Encoder::Cpu,
            crf: 18,
            preset: "ultrafast".into(),
            bitrate: "8M".into(),
            audio: AudioCodec::Aac,
            gain_db: None,
            preview: true,
            seek: true,
        };
        let project = Project::new();
        for result in [
            export_quiet(&project, &spec),
            export_audio_quiet(&project, &bad),
            still_quiet(&project, Seconds::from_integer(0), &bad),
            still_export_quiet(&project, Seconds::from_integer(0), &bad),
        ] {
            assert!(matches!(result, Err(ExportError::NonUtf8Output(_))));
        }
    }

    #[test]
    fn the_deliverable_argv_puts_a_dash_output_behind_the_terminator() {
        let spec = ExportSpec {
            output: PathBuf::from("-out.mp4"),
            encoder: Encoder::Cpu,
            crf: 18,
            preset: "ultrafast".into(),
            bitrate: "8M".into(),
            audio: AudioCodec::Aac,
            gain_db: None,
            preview: false,
            seek: false,
        };
        let args = export_args(
            &plan(&["in.mp4"]),
            &spec,
            Path::new("graph.txt"),
            "vout",
            "aout",
        );
        assert_eq!(
            &args[args.len() - 2..],
            ["--", "-out.mp4"],
            "the output name must follow the option terminator: {args:?}"
        );
        assert_eq!(
            args.iter().filter(|arg| *arg == "--").count(),
            1,
            "exactly one terminator: {args:?}"
        );
    }

    #[test]
    fn the_audio_master_guards_every_input_and_the_output() {
        // The monitor's continuous audio master is its own `-i` loop; no
        // export test exercises it when the project has no audio track.
        let args = audio_master_args(
            &plan(&["a:b.mp4", "/abs/c:d.mp4"]),
            Path::new("graph.txt"),
            Path::new("o:v.m4a"),
        );
        let mut inputs = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if arg == "-i" {
                inputs.push(args[i + 1].clone());
            }
        }
        assert_eq!(inputs, vec!["./a:b.mp4", "/abs/c:d.mp4"]);
        assert_eq!(args.last().map(String::as_str), Some("./o:v.m4a"));
        assert_eq!(args[args.len() - 2], "--", "the output stays positional");
    }

    #[test]
    fn text_placeholders_become_temp_files_with_escaped_paths() {
        let payloads = vec![TextPayload {
            text_token: "__NILE_TEXT_0__".into(),
            font_token: "__NILE_FONT_0__".into(),
            text: "Hello 'x' %{pts}\n".into(),
            font: "/fonts/a:b.ttf".into(),
        }];
        let graph = "drawtext=fontfile=__NILE_FONT_0__:textfile=__NILE_TEXT_0__:expansion=none";
        let materialized = materialize_text(graph, &payloads).expect("materialize");
        assert!(
            !materialized.graph.contains("__NILE_"),
            "{}",
            materialized.graph
        );
        assert!(
            materialized.graph.contains(r"fontfile='/fonts/a\:b.ttf'"),
            "a colon in a font path is escaped for the option parser before graph quoting: {}",
            materialized.graph
        );
        assert_eq!(materialized._files.len(), 1);
        let written = std::fs::read_to_string(materialized._files[0].path()).expect("text file");
        assert_eq!(written, "Hello 'x' %{pts}\n");
    }

    #[test]
    fn a_font_path_spelling_another_token_stays_literal() {
        let payloads = vec![
            TextPayload {
                text_token: "__NILE_TEXT_0__".into(),
                font_token: "__NILE_FONT_0__".into(),
                text: "A".into(),
                font: "/tmp/__NILE_FONT_1__".into(),
            },
            TextPayload {
                text_token: "__NILE_TEXT_1__".into(),
                font_token: "__NILE_FONT_1__".into(),
                text: "B".into(),
                font: "/tmp/b.ttf".into(),
            },
        ];
        let graph = "drawtext=fontfile=__NILE_FONT_0__:textfile=__NILE_TEXT_0__:fontsize=20\n\
             drawtext=fontfile=__NILE_FONT_1__:textfile=__NILE_TEXT_1__:fontsize=20";
        let materialized = materialize_text(graph, &payloads).expect("materialize");
        assert!(
            materialized
                .graph
                .contains("fontfile='/tmp/__NILE_FONT_1__':textfile='"),
            "a token-lookalike font path is not rewritten by the later payload: {}",
            materialized.graph
        );
        assert!(
            materialized.graph.contains("fontfile='/tmp/b.ttf'"),
            "{}",
            materialized.graph
        );
        assert_eq!(materialized.graph.matches("__NILE_FONT_0__").count(), 0);
        assert_eq!(materialized.graph.matches("__NILE_TEXT_0__").count(), 0);
        assert_eq!(materialized.graph.matches("__NILE_TEXT_1__").count(), 0);
    }
}
