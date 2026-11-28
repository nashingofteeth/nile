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

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use nle_core::project::Asset;
use nle_core::timeline::{
    Clip, Effect, Segment, TrackKind, TransitionKind, TransitionSource, crop_passes,
};
use nle_core::{AudioSettings, Project, Seconds, format_seconds};
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::paths::local_path_arg;
use crate::trim::{
    Encoder, FfmpegError, device_args, run_ffmpeg_opt, run_ffmpeg_progress,
    run_ffmpeg_progress_cancel, video_encode_args,
};

/// The sample rate of every rendered mix: 48 kHz.
pub const AUDIO_RATE: u32 = 48_000;
/// The channel layout of every rendered mix: stereo.
pub const AUDIO_LAYOUT: &str = "stereo";

/// EBU R128 target for speech-first delivery: -16 LUFS integrated, -1.5 dBTP
/// true peak, LRA 11 (streaming-normal, not the -23 LUFS broadcast spec).
pub const LOUDNORM_FILTER: &str = "loudnorm=I=-16:TP=-1.5:LRA=11";

/// `loudnorm` measures a digital-silent programme as -inf and emits NaN (or
/// ±inf) samples, which the AAC encoder refuses. Scrub non-finite samples to
/// zero after the resample, before a fade can multiply them (NaN × 0 is still
/// NaN). `aeval` is per-sample; `aformat` restores the planar float format the
/// encoder wants. The mix is always stereo (`AUDIO_LAYOUT`), so there are two
/// channel expressions.
fn silence_guard() -> String {
    format!(
        "aeval=exprs='if(isnan(val(0))+isinf(val(0)),0,val(0))\
|if(isnan(val(1))+isinf(val(1)),0,val(1))',\
aformat=sample_fmts=fltp:sample_rates={AUDIO_RATE}:channel_layouts={AUDIO_LAYOUT}"
    )
}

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

/// One flattened segment for the filter graph.
enum Piece {
    Clip {
        input: usize,
        /// Source in-point (seconds into the file).
        src_start: String,
        /// Source span to trim (seconds of the file).
        src_dur: String,
        /// Timeline span the clip occupies (source / speed).
        out_dur: String,
        /// Exact clip duration.
        duration: Seconds,
        /// Playback rate; `1` is a no-op retime.
        speed: Seconds,
        /// Pre-rendered per-clip effect filters (empty when none).
        effects: String,
        /// A keyed crop renders as its own pass graph.
        keyed: Option<Effect>,
        canvas: Option<(u32, u32)>,
        has_audio: bool,
    },
    Gap {
        dur: String,
    },
}

/// The per-clip effect filters, joined for the chain — empty when there
/// are none, otherwise `f1,f2,` (the trailing comma is the separator before
/// the normalize `scale`). The chain runs before the normalize `scale`, so
/// any effect that measures the frame — crop, scale, and the distance an
/// offset moves — resolves against the asset's own frame, not the output.
fn clip_effects(c: &Clip, asset: &Asset, fallback: (u32, u32)) -> Result<String, CompileError> {
    if keyed_crop(c).is_some() {
        return Err(CompileError::KeyedCropEffects);
    }
    effect_chain(&c.effects, asset, fallback)
}

/// The effect filters for a chain, joined and comma-terminated (empty when
/// nothing renders). `Effect::chain` threads the picture box through the
/// effects, so a crop resolves against a prior scale (and vice versa).
fn effect_chain(
    effects: &[Effect],
    asset: &Asset,
    fallback: (u32, u32),
) -> Result<String, CompileError> {
    if effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    }) {
        return Err(CompileError::KeyedCropTransition);
    }
    if effects.is_empty() {
        return Ok(String::new());
    }
    let needs_geometry = effects.iter().any(|e| {
        matches!(
            e,
            Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
        )
    });
    let canvas = if needs_geometry {
        asset
            .video_size()
            .ok_or(CompileError::MissingGeometry(asset.id))?
    } else {
        fallback
    };
    let chain = Effect::chain(effects, canvas);
    if chain.is_empty() {
        Ok(chain)
    } else {
        Ok(format!("{chain},"))
    }
}

/// The video retime stage. At 1× this is exactly the old
/// `setpts=PTS-STARTPTS`, so the simple-case graph stays byte-identical.
fn video_setpts(speed: &Seconds) -> String {
    if *speed == Seconds::from_integer(1) {
        "setpts=PTS-STARTPTS".to_string()
    } else {
        format!("setpts=(PTS-STARTPTS)/{}", format_seconds(speed))
    }
}

/// The audio retime stage (empty at 1×). `atempo` only accepts a limited
/// factor range, so an extreme speed (e.g. 0.4×) is split into a chain.
fn audio_atempo(speed: &Seconds) -> String {
    if *speed == Seconds::from_integer(1) {
        return String::new();
    }
    let mut f = secs_f64(speed);
    let mut parts: Vec<f64> = Vec::new();
    while f < 0.5 {
        parts.push(0.5);
        f /= 0.5;
    }
    while f > 2.0 {
        parts.push(2.0);
        f /= 2.0;
    }
    parts.push(f);
    parts
        .iter()
        .map(|p| format!(",atempo={}", trim_f64(*p)))
        .collect()
}

/// Compact decimal for a filter factor (avoids trailing zeros).
fn trim_f64(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Does any unmuted track hold a source with an audio stream? A video-only
/// programme is padded with silence, and `loudnorm` errors on a fully digital
/// silent input, so audio post is skipped when there is nothing to shape.
fn has_audio_material(project: &Project) -> bool {
    project
        .timeline
        .tracks
        .iter()
        .filter(|track| !track.muted)
        .flat_map(|track| track.segments.iter())
        .any(|segment| match segment {
            Segment::Clip(clip) => project
                .asset(clip.asset)
                .is_some_and(|asset| asset.probe.has_audio()),
            Segment::Transition(tr) => [&tr.a, &tr.b].iter().any(|side| {
                side.asset()
                    .and_then(|id| project.asset(id))
                    .is_some_and(|asset| asset.probe.has_audio())
            }),
            Segment::Gap(_) => false,
        })
}

/// The sequence's audio-post filters, appended to the final mixed chain.
/// Empty when the sequence opts out — the classic graph stays byte-identical.
/// Normalize is followed by the silence guard (see `silence_guard`); fades are
/// clamped to the programme length, so `st` is never negative even when a
/// setting outlives the clip it was set for.
fn audio_post_chain(audio: &AudioSettings, duration: Seconds, audible: bool) -> String {
    if !audible {
        return String::new();
    }
    let mut chain = String::new();
    if audio.normalize {
        chain.push(',');
        chain.push_str(LOUDNORM_FILTER);
        // `loudnorm` upsamples its output to 192 kHz; pin the mix back to the
        // graph's 48 kHz so the encoder and the monitor see one rate. A
        // fades-only chain is already 48 kHz and needs no resample.
        chain.push_str(",aresample=48000");
        // A silent-but-present stream reaches loudnorm (the structural gate
        // only sees the stream), so scrub its non-finite output to silence
        // before the fades; otherwise the AAC encoder rejects the export.
        chain.push(',');
        chain.push_str(&silence_guard());
    }
    let zero = Seconds::from_integer(0);
    let total = secs_f64(&duration).max(0.0);
    if audio.fade_in > zero && total > 0.0 {
        let d = secs_f64(&audio.fade_in).min(total);
        chain.push_str(&format!(",afade=t=in:st=0:d={}", trim_f64(d)));
    }
    if audio.fade_out > zero && total > 0.0 {
        let d = secs_f64(&audio.fade_out).min(total);
        let start = (total - d).max(0.0);
        chain.push_str(&format!(
            ",afade=t=out:st={}:d={}",
            trim_f64(start),
            trim_f64(d)
        ));
    }
    chain
}

/// The same chain as an `-af` argument for a caller that joins audio first
/// (the chunk scheduler's final mux). `None` when the sequence opts out or
/// there is no audio material to shape.
pub fn audio_post_filter(project: &Project) -> Option<String> {
    let chain = audio_post_chain(
        &project.audio,
        project.timeline.end(),
        has_audio_material(project),
    );
    let chain = chain.strip_prefix(',').unwrap_or(&chain);
    (!chain.is_empty()).then(|| chain.to_string())
}

fn keyed_crop(clip: &Clip) -> Option<&Effect> {
    clip.effects.iter().find(|effect| {
        matches!(
            effect,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    })
}

fn even(value: i64, max: i64) -> i64 {
    let value = value.clamp(2, max.max(2));
    let even = value & !1;
    even.max(2).min(max & !1).max(2)
}

fn window_pixels(canvas: (u32, u32), x: f64, y: f64, w: f64, h: f64) -> (i64, i64, i64, i64) {
    let (cw, ch) = (canvas.0 as i64, canvas.1 as i64);
    let px = ((cw as f64 * x / 100.0).round() as i64).clamp(0, cw - 2) & !1;
    let py = ((ch as f64 * y / 100.0).round() as i64).clamp(0, ch - 2) & !1;
    let pw = even((cw as f64 * w / 100.0).round() as i64, cw - px);
    let ph = even((ch as f64 * h / 100.0).round() as i64, ch - py);
    (pw, ph, px, py)
}

/// A pass's x/y expression, clamped to the travel its (constant) size leaves.
/// A pass keeps the starting key's `w`/`h` while x/y move toward a differently
/// sized next key, so the raw interpolation can run past `100 - w`/`100 - h`;
/// the crop filter would clamp its own source rect but `overlay` places the
/// padded layer at the raw x/y, sliding it off the canvas. Clamp here so the
/// rendered frame is pinned exactly like the window the model writes back and
/// the CV checks sample (both run `clamp_crop_window`; a raw `crop_passes`
/// window is *not* the rendered one).
fn move_expr(a: f64, b: f64, dur: Seconds, cap: f64) -> String {
    let linear = if a == b {
        a.to_string()
    } else if *dur.denom() == 1 {
        format!("{a}+({b}-{a})*t/{}", dur.numer())
    } else {
        // Multiply by the exact rational duration. Formatting `11/10` as
        // `1.1` and dividing loses the last bit on frames whose x lands on an
        // integer pixel, and the crop filter truncates that to ±1 px; `*10/11`
        // keeps the division integral where the cross product is.
        format!("{a}+({b}-{a})*t*{}/{}", dur.denom(), dur.numer())
    };
    // An f64 endpoint sampled from a key can be one ulp below the integer
    // pixel the whole pass evaluates to (e.g. 7.999999999999998); crop then
    // truncates it to the previous pixel. Round to nearest *before* the crop
    // filter truncates, for both the raw ramp and the clamped cap. This fixes
    // only the integer-boundary ulp: half-integer authored values can still
    // straddle `.5` differently until the planner and cut sampling share one
    // lattice.
    let raw = format!("round({linear})");
    if b <= cap {
        raw
    } else {
        // The comma is a filter separator inside a filter-graph value, so it
        // needs its own backslash; the graph quote is not enough.
        format!("min({raw}\\,round({cap}))")
    }
}

#[allow(clippy::too_many_arguments)]
fn keyed_crop_video(
    input: usize,
    src_start: &str,
    src_dur: &str,
    duration: Seconds,
    speed: &Seconds,
    effect: &Effect,
    canvas: (u32, u32),
    out: (u32, u32),
    alpha: bool,
    fps: &str,
    label: &str,
) -> Result<String, CompileError> {
    // The pass plan is nle-core's: the CV checks sample the same ranges and
    // windows, so a head ramp or size step cannot drift between render and
    // verification.
    let passes = crop_passes(effect, duration);
    if passes.is_empty() {
        return Err(CompileError::KeyedCropEffects);
    }
    let base = format!("{label}_b");
    let mut graph = format!(
        "[{input}:v]trim=start={src_start}:duration={src_dur},{},format=yuva420p[{base}];\n",
        video_setpts(speed)
    );
    let n = passes.len();
    if n > 1 {
        let outputs: String = (0..n).map(|i| format!("[{label}_p{i}]")).collect();
        graph.push_str(&format!("[{base}]split={n}{outputs};\n"));
    }
    let mut q_labels = Vec::with_capacity(n);
    for (i, pass) in passes.iter().enumerate() {
        let source = if n > 1 {
            format!("[{label}_p{i}]")
        } else {
            format!("[{base}]")
        };
        let dur = pass.end - pass.start;
        let dur_s = format_seconds(&dur);
        let (pw, ph, _, _) = window_pixels(canvas, pass.x0, pass.y0, pass.w, pass.h);
        // Keep the moving x/y in fractional pixels: rounding the pass endpoint
        // to an even pixel would change the ramp slope, and a truncated split
        // pass would then differ from the whole one by ±1 px between frames.
        let px0 = canvas.0 as f64 * pass.x0 / 100.0;
        let py0 = canvas.1 as f64 * pass.y0 / 100.0;
        let px1 = canvas.0 as f64 * pass.x1 / 100.0;
        let py1 = canvas.1 as f64 * pass.y1 / 100.0;
        // The pass's own size fixes the travel; a shrinking next key must not
        // push the visible window off the canvas between here and there.
        let cap_x = (canvas.0 as f64 * (100.0 - pass.w) / 100.0).max(0.0);
        let cap_y = (canvas.1 as f64 * (100.0 - pass.h) / 100.0).max(0.0);
        let xexpr = move_expr(px0, px1, dur, cap_x);
        let yexpr = move_expr(py0, py1, dur, cap_y);
        let c = format!("{label}_c{i}");
        let bg = format!("{label}_g{i}");
        let q = if n == 1 {
            label.to_string()
        } else {
            format!("{label}_q{i}")
        };
        graph.push_str(&format!(
            "{source}trim=start={}:end={},setpts=PTS-STARTPTS,\
             format=yuva420p,crop={pw}:{ph}:{xexpr}:{yexpr},fps={fps}[{c}];\n",
            format_seconds(&pass.start),
            format_seconds(&pass.end)
        ));
        graph.push_str(&format!(
            "color=c=black:s={}x{}:r={fps}:d={dur_s},format=yuva420p,\
             colorchannelmixer=rr=0:gg=0:bb=0:aa=0[{bg}];\n",
            canvas.0, canvas.1
        ));
        let fmt = if alpha { "yuva420p" } else { "yuv420p" };
        graph.push_str(&format!(
            "[{bg}][{c}]overlay=x='{xexpr}':y='{yexpr}':format=auto,\
             scale={}:{},setsar=1,format={fmt}[{q}];\n",
            out.0, out.1
        ));
        q_labels.push(format!("[{q}]"));
    }
    if n > 1 {
        graph.push_str(&format!(
            "{}concat=n={n}:v=1:a=0[{label}];\n",
            q_labels.concat()
        ));
    }
    Ok(graph)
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

/// The classic single-video-track graph: per-segment chains, one concat.
fn compile_single_video(project: &Project) -> Result<ExportPlan, CompileError> {
    let track = project
        .timeline
        .video_track()
        .ok_or(CompileError::NoVideoTrack)?;
    if track.segments.is_empty() {
        return Err(CompileError::Empty);
    }
    let fps = project.fps.ok_or(CompileError::NoFps)?;
    let settings = project.video.as_ref().ok_or(CompileError::NoSize)?;
    let (w, h) = (settings.width, settings.height);
    let fps_s = format!("{}/{}", fps.numer(), fps.denom());

    let mut pieces: Vec<Piece> = Vec::new();
    let mut input_of: HashMap<u32, usize> = HashMap::new();
    let mut inputs: Vec<PathBuf> = Vec::new();

    for seg in &track.segments {
        match seg {
            Segment::Transition(_) => return Err(CompileError::Transition),
            Segment::Clip(c) => {
                let asset = project
                    .asset(c.asset)
                    .ok_or(CompileError::MissingAsset(c.asset))?;
                // One -i per distinct asset; the graph is sequential, so
                // inputs are never busy twice.
                let input = *input_of.entry(c.asset).or_insert_with(|| {
                    inputs.push(asset.path.clone());
                    inputs.len() - 1
                });
                let keyed = keyed_crop(c).cloned();
                if keyed.is_some() && c.effects.len() > 1 {
                    return Err(CompileError::KeyedCropEffects);
                }
                pieces.push(Piece::Clip {
                    input,
                    src_start: format_seconds(&c.asset_in),
                    src_dur: format_seconds(&c.source_duration()),
                    out_dur: format_seconds(&c.duration()),
                    duration: c.duration(),
                    speed: c.speed,
                    effects: if keyed.is_some() {
                        String::new()
                    } else {
                        clip_effects(c, asset, (w, h))?
                    },
                    keyed,
                    canvas: asset.video_size(),
                    has_audio: asset.probe.has_audio(),
                });
            }
            Segment::Gap(g) => pieces.push(Piece::Gap {
                dur: format_seconds(&g.duration),
            }),
        }
    }

    // Emit the graph.
    let duration = track.end();
    let audio_post = audio_post_chain(&project.audio, duration, has_audio_material(project));
    let mut graph = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Clip {
                input,
                src_start,
                src_dur,
                out_dur,
                duration,
                speed,
                effects,
                keyed,
                canvas,
                has_audio,
            } => {
                if let Some(effect) = keyed {
                    graph.push_str(&keyed_crop_video(
                        *input,
                        src_start,
                        src_dur,
                        *duration,
                        speed,
                        effect,
                        canvas.unwrap_or((w, h)),
                        (w, h),
                        false,
                        &fps_s,
                        &format!("v{i}"),
                    )?);
                } else {
                    graph.push_str(&format!(
                        "[{input}:v]trim=start={src_start}:duration={src_dur},{setpts},{effects}\
                         scale={w}:{h},setsar=1,fps={fps_s},format=yuv420p[v{i}];\n",
                        setpts = video_setpts(speed),
                    ));
                }
                if *has_audio {
                    graph.push_str(&format!(
                        "[{input}:a]atrim=start={src_start}:duration={src_dur},asetpts=PTS-STARTPTS{atempo},\
                         aformat=sample_rates={rate}:channel_layouts={layout}[a{i}];\n",
                        atempo = audio_atempo(speed),
                        rate = AUDIO_RATE,
                        layout = AUDIO_LAYOUT
                    ));
                } else {
                    graph.push_str(&format!(
                        "anullsrc=r={rate}:cl={layout},atrim=duration={out_dur},\
                         asetpts=PTS-STARTPTS[a{i}];\n",
                        rate = AUDIO_RATE,
                        layout = AUDIO_LAYOUT
                    ));
                }
            }
            Piece::Gap { dur } => {
                graph.push_str(&format!(
                    "color=c=black:s={w}x{h}:r={fps_s}:d={dur},format=yuv420p[v{i}];\n"
                ));
                graph.push_str(&format!(
                    "anullsrc=r={rate}:cl={layout},atrim=duration={dur},\
                     asetpts=PTS-STARTPTS[a{i}];\n",
                    rate = AUDIO_RATE,
                    layout = AUDIO_LAYOUT
                ));
            }
        }
    }
    let n = pieces.len();
    let v_in: String = (0..n).map(|i| format!("[v{i}]")).collect();
    let a_in: String = (0..n).map(|i| format!("[a{i}]")).collect();
    graph.push_str(&format!("{v_in}concat=n={n}:v=1:a=0[vout];\n"));
    graph.push_str(&format!("{a_in}concat=n={n}:v=0:a=1{audio_post}[aout]\n"));

    let frames = (secs_f64(&duration) * secs_f64(&fps)).round() as i64;
    Ok(ExportPlan {
        inputs,
        graph,
        width: w,
        height: h,
        fps,
        frames,
        duration,
    })
}

/// Multi-track graph: each video track is a layer composited bottom→top
/// with `overlay` — gaps in an upper layer are transparent (`black@0.0`,
/// `yuva420p`) so lower layers show through; the bottom layer's gaps are
/// opaque black. Every track's audio is summed with `amix`. Each layer is
/// padded to the timeline length so overlay/amix span the whole timeline
/// regardless of individual track lengths.
fn compile_multi_track(project: &Project) -> Result<ExportPlan, CompileError> {
    let fps = project.fps.ok_or(CompileError::NoFps)?;
    let settings = project.video.as_ref().ok_or(CompileError::NoSize)?;
    let (w, h) = (settings.width, settings.height);
    let fps_s = format!("{}/{}", fps.numer(), fps.denom());
    let geo = Geometry {
        w,
        h,
        fps_s: &fps_s,
    };
    let total = project.timeline.end();
    if total <= Seconds::from_integer(0) {
        return Err(CompileError::Empty);
    }
    if project.timeline.video_tracks().next().is_none() {
        return Err(CompileError::NoVideoTrack);
    }

    let audio_post = audio_post_chain(&project.audio, total, has_audio_material(project));
    let mut graph = String::new();
    let mut input_of: HashMap<u32, usize> = HashMap::new();
    let mut inputs: Vec<PathBuf> = Vec::new();

    // Video tracks are always layers (an empty one is a black base or a
    // no-op transparent overlay); an empty audio track would add only
    // silence, so it is skipped. A muted track contributes nothing.
    let included: Vec<usize> = project
        .timeline
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.muted && (t.kind == TrackKind::Video || !t.segments.is_empty()))
        .map(|(i, _)| i)
        .collect();
    let base_video = included
        .iter()
        .copied()
        .find(|&i| project.timeline.tracks[i].kind == TrackKind::Video);

    let mut video_labels: Vec<String> = Vec::new();
    let mut audio_labels: Vec<String> = Vec::new();

    for &ti in &included {
        let track = &project.timeline.tracks[ti];
        let is_video = track.kind == TrackKind::Video;
        // Upper video layers are transparent where they have no clip.
        let transparent = is_video && Some(ti) != base_video;
        let mut v_labels: Vec<String> = Vec::new();
        let mut a_labels: Vec<String> = Vec::new();
        let mut idx = 0usize;

        for seg in &track.segments {
            match seg {
                // A transition: two source sides, each retimed to exactly
                // `dur`, crossfaded into one video output and one audio.
                // Video-only: the edit paths refuse one on an audio track
                // (`TransitionsNeedVideo`), and a hand-edited project that
                // holds one must not compile into a graph whose xfade
                // reads a stream that isn't there.
                Segment::Transition(tr) => {
                    if !is_video {
                        return Err(CompileError::TransitionOnAudioTrack);
                    }
                    let dur = tr.dur;
                    let dur_s = format_seconds(&dur);
                    let (mut vl, mut al) = (Vec::new(), Vec::new());
                    for (side, tag) in [(&tr.a, "a"), (&tr.b, "b")] {
                        let v = format!("t{ti}_{idx}_v{tag}");
                        let a = format!("t{ti}_{idx}_a{tag}");
                        match side {
                            TransitionSource::Black => {
                                graph.push_str(&format!(
                                    "color=c=black:s={w}x{h}:r={fps_s}:d={dur_s},\
                                     format=yuva420p[{v}];\n"
                                ));
                                graph.push_str(&format!(
                                    "anullsrc=r={rate}:cl={layout},atrim=duration={dur_s},\
                                     asetpts=PTS-STARTPTS[{a}];\n",
                                    rate = AUDIO_RATE,
                                    layout = AUDIO_LAYOUT
                                ));
                            }
                            TransitionSource::Clip {
                                asset: asset_id,
                                src_in,
                                src_out,
                                effects,
                            } => {
                                let asset = project
                                    .asset(*asset_id)
                                    .ok_or(CompileError::MissingAsset(*asset_id))?;
                                let input = *input_of.entry(*asset_id).or_insert_with(|| {
                                    inputs.push(asset.path.clone());
                                    inputs.len() - 1
                                });
                                let src_start = format_seconds(src_in);
                                let src_dur = format_seconds(&(*src_out - *src_in));
                                // The span renders into `dur`, so its rate is
                                // source-per-timeline = src_dur / dur.
                                let speed = (*src_out - *src_in) / dur;
                                // The side is the neighbour's material, so its
                                // effects apply here too (the monitor proxy and
                                // the export use this same chain).
                                let fx = effect_chain(effects, asset, (w, h))?;
                                graph.push_str(&format!(
                                    "[{input}:v]trim=start={src_start}:duration={src_dur},\
                                     {setpts},{fx}scale={w}:{h},setsar=1,fps={fps_s},\
                                     format=yuva420p[{v}];\n",
                                    setpts = video_setpts(&speed)
                                ));
                                if asset.probe.has_audio() {
                                    graph.push_str(&format!(
                                        "[{input}:a]atrim=start={src_start}:duration={src_dur},\
                                         asetpts=PTS-STARTPTS{atempo},aformat=sample_rates={rate}:\
                                         channel_layouts={layout}[{a}];\n",
                                        atempo = audio_atempo(&speed),
                                        rate = AUDIO_RATE,
                                        layout = AUDIO_LAYOUT
                                    ));
                                } else {
                                    graph.push_str(&format!(
                                        "anullsrc=r={rate}:cl={layout},atrim=duration={dur_s},\
                                         asetpts=PTS-STARTPTS[{a}];\n",
                                        rate = AUDIO_RATE,
                                        layout = AUDIO_LAYOUT
                                    ));
                                }
                            }
                        }
                        vl.push(v);
                        al.push(a);
                    }
                    let xfade = match tr.kind {
                        TransitionKind::Dissolve => "fade",
                        TransitionKind::FadeBlack => "fadeblack",
                    };
                    graph.push_str(&format!(
                        "[{}][{}]xfade=transition={xfade}:duration={dur_s}:offset=0,\
                         format=yuva420p[v{ti}_{idx}];\n",
                        vl[0], vl[1]
                    ));
                    graph.push_str(&format!(
                        "[{}][{}]acrossfade=d={dur_s}[a{ti}_{idx}];\n",
                        al[0], al[1]
                    ));
                    v_labels.push(format!("[v{ti}_{idx}]"));
                    a_labels.push(format!("[a{ti}_{idx}]"));
                }
                Segment::Clip(c) => {
                    let asset = project
                        .asset(c.asset)
                        .ok_or(CompileError::MissingAsset(c.asset))?;
                    let input = *input_of.entry(c.asset).or_insert_with(|| {
                        inputs.push(asset.path.clone());
                        inputs.len() - 1
                    });
                    let src_start = format_seconds(&c.asset_in);
                    let src_dur = format_seconds(&c.source_duration());
                    let out_dur = format_seconds(&c.duration());
                    if is_video {
                        if keyed_crop(c).is_some() && c.effects.len() > 1 {
                            return Err(CompileError::KeyedCropEffects);
                        }
                        if let Some(effect) = keyed_crop(c) {
                            graph.push_str(&keyed_crop_video(
                                input,
                                &src_start,
                                &src_dur,
                                c.duration(),
                                &c.speed,
                                effect,
                                asset
                                    .video_size()
                                    .ok_or(CompileError::MissingGeometry(c.asset))?,
                                (w, h),
                                true,
                                &fps_s,
                                &format!("v{ti}_{idx}"),
                            )?);
                        } else {
                            graph.push_str(&format!(
                                "[{input}:v]trim=start={src_start}:duration={src_dur},{setpts},{effects}\
                                 scale={w}:{h},setsar=1,fps={fps_s},format=yuva420p[v{ti}_{idx}];\n",
                                setpts = video_setpts(&c.speed),
                                effects = clip_effects(c, asset, (w, h))?,
                            ));
                        }
                        v_labels.push(format!("[v{ti}_{idx}]"));
                    }
                    if asset.probe.has_audio() {
                        graph.push_str(&format!(
                            "[{input}:a]atrim=start={src_start}:duration={src_dur},asetpts=PTS-STARTPTS{atempo},\
                             aformat=sample_rates={rate}:channel_layouts={layout}[a{ti}_{idx}];\n",
                            atempo = audio_atempo(&c.speed),
                            rate = AUDIO_RATE,
                            layout = AUDIO_LAYOUT
                        ));
                        a_labels.push(format!("[a{ti}_{idx}]"));
                    } else {
                        push_audio_silence(&mut graph, &mut a_labels, &out_dur, ti, idx);
                    }
                }
                Segment::Gap(g) => {
                    let dur = format_seconds(&g.duration);
                    if is_video {
                        push_video_gap(&mut graph, &mut v_labels, &geo, transparent, &dur, ti, idx);
                    }
                    push_audio_silence(&mut graph, &mut a_labels, &dur, ti, idx);
                }
            }
            idx += 1;
        }

        // Pad the layer out to the timeline length so every layer spans it.
        if track.end() < total {
            let dur = format_seconds(&(total - track.end()));
            if is_video {
                push_video_gap(&mut graph, &mut v_labels, &geo, transparent, &dur, ti, idx);
            }
            push_audio_silence(&mut graph, &mut a_labels, &dur, ti, idx);
            idx += 1;
        }

        let n = idx;
        let v_in: String = v_labels.concat();
        let a_in: String = a_labels.concat();
        if is_video {
            graph.push_str(&format!("{v_in}concat=n={n}:v=1:a=0[vt{ti}];\n"));
            video_labels.push(format!("[vt{ti}]"));
        }
        graph.push_str(&format!("{a_in}concat=n={n}:v=0:a=1[at{ti}];\n"));
        audio_labels.push(format!("[at{ti}]"));
    }

    // Video: overlay bottom→top (all layers are yuva420p), then drop alpha.
    if video_labels.is_empty() {
        return Err(CompileError::NoVideoTrack);
    }
    let mut vcomp = video_labels[0].clone();
    for (k, top) in video_labels[1..].iter().enumerate() {
        let out = format!("ov{k}");
        graph.push_str(&format!("{vcomp}{top}overlay=format=auto[{out}];\n"));
        vcomp = format!("[{out}]");
    }
    graph.push_str(&format!("{vcomp}format=yuv420p[vout];\n"));

    // Audio: sum every track.
    if audio_labels.len() == 1 {
        graph.push_str(&format!("{}anull{audio_post}[aout]\n", audio_labels[0]));
    } else {
        let ins: String = audio_labels.concat();
        let n = audio_labels.len();
        graph.push_str(&format!(
            "{ins}amix=inputs={n}:normalize=0{audio_post}[aout]\n"
        ));
    }

    let frames = (secs_f64(&total) * secs_f64(&fps)).round() as i64;
    Ok(ExportPlan {
        inputs,
        graph,
        width: w,
        height: h,
        fps,
        frames,
        duration: total,
    })
}

/// Output geometry shared by the multi-track emit helpers.
struct Geometry<'a> {
    w: u32,
    h: u32,
    fps_s: &'a str,
}

/// A gap on a video layer: opaque black (base) or fully transparent (upper).
fn push_video_gap(
    graph: &mut String,
    labels: &mut Vec<String>,
    geo: &Geometry,
    transparent: bool,
    dur: &str,
    ti: usize,
    idx: usize,
) {
    let color = if transparent { "black@0.0" } else { "black" };
    graph.push_str(&format!(
        "color=c={color}:s={w}x{h}:r={fps}:d={dur},format=yuva420p[v{ti}_{idx}];\n",
        w = geo.w,
        h = geo.h,
        fps = geo.fps_s
    ));
    labels.push(format!("[v{ti}_{idx}]"));
}

/// A silence segment for a track's audio. Pushes its output label too.
fn push_audio_silence(
    graph: &mut String,
    labels: &mut Vec<String>,
    dur: &str,
    ti: usize,
    idx: usize,
) {
    graph.push_str(&format!(
        "anullsrc=r={rate}:cl={layout},atrim=duration={dur},\
         asetpts=PTS-STARTPTS[a{ti}_{idx}];\n",
        rate = AUDIO_RATE,
        layout = AUDIO_LAYOUT
    ));
    labels.push(format!("[a{ti}_{idx}]"));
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

fn secs_f64(t: &Seconds) -> f64 {
    *t.numer() as f64 / *t.denom() as f64
}

#[cfg(test)]
mod tests;
