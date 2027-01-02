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

use std::borrow::Cow;
use std::path::PathBuf;

use nle_core::timeline::Segment;
use nle_core::{FlattenError, Project, Seconds, flatten_sequence};
use thiserror::Error;

use crate::trim::FfmpegError;

mod adjustment;
mod dip;
mod effects;
mod export;
mod filter;
mod stack;
mod text;
mod track;
pub use export::{
    AudioCodec, ExportSpec, export, export_audio_quiet, export_quiet, export_quiet_progress,
    export_quiet_progress_cancel, export_range_quiet, still_export_quiet, still_quiet,
};
#[cfg(test)]
use export::{apply_encoder_tail, explain_old_ffmpeg, still_args, still_command};
#[cfg(test)]
use filter::audio_post_chain;
pub use filter::{
    AUDIO_LAYOUT, AUDIO_RATE, LOUDNORM_FILTER, audio_post_filter, audio_post_filter_with_gain,
};
pub mod normalize;
pub use normalize::measure_normalize_gain;
pub use text::resolved_text_font;
use track::{compile_multi_track, compile_single_video};

/// Whether an unmuted audio track carries any segment (even a gap is a
/// deliberate silent span).
fn has_audio_track_material(project: &Project) -> bool {
    project
        .timeline
        .audio_tracks()
        .any(|track| !track.muted && !track.segments.is_empty())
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
    /// A percentage crop/scale/offset/matte needs the asset's picture size, which is unknown.
    #[error("asset #{0} has no picture size — cannot resolve a percentage crop")]
    MissingGeometry(u32),
    /// A keyframed effect sits inside a transition boundary.
    #[error("an animated effect can't render inside a transition")]
    KeyedEffectTransition,
    /// A transition side's source span or rate is not a representable rational.
    #[error("transition #{0}: source span or rate is too large to represent")]
    TransitionRate(u32),
    /// A transition is shorter than one whole frame.
    #[error("transition #{0}: length is not a positive whole frame")]
    TransitionLength(u32),
    /// A keyed-effect pass spans a range the exact rational cannot represent.
    #[error("a keyed effect pass has a span too large to represent")]
    CropSpan,
    /// A keyed clip stack or adjustment span needs more frame passes than
    /// the graph compiler's bounded pass cap.
    #[error("a keyed effect needs more than {limit} frame passes — split the clip")]
    KeyedPassLimit {
        /// Maximum frame passes one keyed stack or adjustment span compiles.
        limit: i64,
    },
    /// A text segment sits on an audio track.
    #[error("a text is on an audio track — text is video-only")]
    TextOnAudioTrack,
    /// No system font candidate exists; the style must name a font file.
    #[error("no system font found — pass --font with a font file path")]
    NoSystemFont,
    /// An explicit font path does not exist.
    #[error("font file not found: {0}")]
    MissingFont(String),
    /// The classic single-video concat path cannot render text.
    #[error("a text must render through the multi-track graph")]
    TextNeedsMultiTrack,
    /// An adjustment layer sits on an audio track.
    #[error("an adjustment layer is on an audio track — adjustment layers are video-only")]
    AdjustmentOnAudioTrack,
    /// The classic single-video concat path cannot apply an adjustment layer
    /// to the composite.
    #[error("an adjustment layer must render through the multi-track graph")]
    AdjustmentNeedsMultiTrack,
    /// The active timeline's nested windows could not be flattened into a
    /// renderable flat timeline; the resolver error names the sequence,
    /// segment and setting at fault.
    #[error(transparent)]
    Flatten(#[from] FlattenError),
}

/// Whether the active timeline holds a nested-sequence segment.
fn has_nested_segment(project: &Project) -> bool {
    project.timeline.tracks.iter().any(|track| {
        track
            .segments
            .iter()
            .any(|segment| matches!(segment, Segment::Sequence(_)))
    })
}

/// A project view for graph compilation: the active sequence's nested windows
/// resolved through the pure flatten resolver, or the borrowed project
/// untouched when it has no nested segments (keeping flat graphs byte-identical).
pub(super) fn flattened_project(project: &Project) -> Result<Cow<'_, Project>, CompileError> {
    if !has_nested_segment(project) {
        return Ok(Cow::Borrowed(project));
    }
    let sequence = project.active_id();
    let flat = flatten_sequence(project, sequence, None)?;
    Ok(Cow::Owned(project.with_active_timeline(flat.timeline)))
}

/// Does any segment carry an alpha matte effect? A matte must composite over
/// black (or the track below), so such a project uses the multi-track graph.
pub(crate) fn has_matte(project: &Project) -> bool {
    project.timeline.tracks.iter().any(|track| {
        track.segments.iter().any(|segment| match segment {
            Segment::Clip(c) => effects::effects_have_matte(&c.effects),
            Segment::Adjustment(a) => effects::effects_have_matte(&a.effects),
            Segment::Transition(t) => [&t.a, &t.b].into_iter().any(|side| match side {
                nle_core::timeline::TransitionSource::Clip { effects, .. } => {
                    effects::effects_have_matte(effects)
                }
                nle_core::timeline::TransitionSource::Black => false,
            }),
            Segment::Gap(_) | Segment::Text(_) | Segment::Sequence(_) => false,
        })
    })
}

/// Does any track hold an adjustment layer? Such a project must use the
/// multi-track graph so the stack can apply to the accumulated composite.
pub(crate) fn has_adjustment(project: &Project) -> bool {
    project.timeline.tracks.iter().any(|track| {
        track
            .segments
            .iter()
            .any(|segment| matches!(segment, Segment::Adjustment(_)))
    })
}

/// One text payload the graph references through `text_token`/`font_token`
/// placeholders. The exporter writes `text` to a temp file and substitutes
/// both tokens with the real path before running ffmpeg; compiling the graph
/// stays pure and testable without a font or temp file.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPayload {
    /// Token the graph's `textfile=` option carries.
    pub text_token: String,
    /// Token the graph's `fontfile=` option carries.
    pub font_token: String,
    /// Exact text written to the temp file (`expansion=none` keeps it literal).
    pub text: String,
    /// Resolved font path.
    pub font: String,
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
    /// The output path cannot be passed losslessly through ffmpeg's argv.
    #[error("export output path must be valid UTF-8 for ffmpeg: {0:?}")]
    NonUtf8Output(PathBuf),
    /// An input media path cannot be passed losslessly through ffmpeg's argv.
    #[error("export input path must be valid UTF-8 for ffmpeg: {0:?}")]
    NonUtf8Input(PathBuf),
}

/// A compiled, ready-to-run export.
pub struct ExportPlan {
    /// Distinct input files, in the order their `-i` args must appear.
    pub inputs: Vec<PathBuf>,
    /// The earliest source time each input is used at, parallel to `inputs`.
    /// A seeking render (`ExportSpec::seek`) seeks here (`-ss` + `-copyts`);
    /// a plain deliverable ignores it, so its argv (and bytes) stay as they
    /// were. Seeking is orthogonal to preview keyed quality, so a deliverable
    /// bake can seek without lowering quality.
    pub input_starts: Vec<nle_core::Seconds>,
    /// Whether each input is a still image, parallel to `inputs`. The graph
    /// loops it (`-loop 1`) so a clip of any length produces frames.
    pub input_images: Vec<bool>,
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
    /// Text payloads the graph references by placeholder token, in compile
    /// order. Empty when the project holds no text.
    pub texts: Vec<TextPayload>,
}

/// Translate the project's tracks into an ffmpeg graph. A single video
/// track with no separate audio uses the classic concat path (byte-for-
/// byte unchanged); anything else composites video tracks (`overlay`) and
/// mixes audio (`amix`).
pub fn compile_export(project: &Project) -> Result<ExportPlan, CompileError> {
    compile_export_with_gain(project, None)
}

/// [`compile_export`] with an explicit static normalize/pre-gain amount; the
/// caller measures the programme once and applies the same gain to every
/// chunk or output.
pub fn compile_export_with_gain(
    project: &Project,
    gain_db: Option<f64>,
) -> Result<ExportPlan, CompileError> {
    compile_export_with_quality(project, gain_db, false)
}

/// [`compile_export_with_gain`] with preview quality: keyed crops render at 1x
/// the source instead of the export's 2x supersample. Proxies, the stream and
/// stills pass `true`; a deliverable passes `false`.
pub fn compile_export_with_quality(
    project: &Project,
    gain_db: Option<f64>,
    preview: bool,
) -> Result<ExportPlan, CompileError> {
    let flat = flattened_project(project)?;
    let project = flat.as_ref();
    // A muted picture is black, not absent: an unmuted audio track can still
    // carry the programme (the monitor renders that composite). Only refuse
    // when there is no audio material either.
    if project.timeline.video_tracks().all(|t| t.muted) && !has_audio_track_material(project) {
        return Err(CompileError::AllMuted);
    }
    let video_count = project.timeline.video_tracks().count();
    let audio_count = project.timeline.audio_tracks().count();
    // The classic path is byte-identical only for the simple case — and it
    // can't express a transition or a text (drawtext needs the overlay graph),
    // so those fall through.
    let has_graph_only = has_matte(project)
        || project.timeline.tracks.iter().any(|t| {
            t.segments.iter().any(|s| {
                matches!(
                    s,
                    Segment::Transition(_)
                        | Segment::Text(_)
                        | Segment::Adjustment(_)
                        | Segment::Sequence(_)
                )
            })
        });
    if video_count <= 1
        && audio_count == 0
        && !has_graph_only
        && project.audio_source == nle_core::AudioSource::Mix
    {
        return compile_single_video(project, gain_db, preview, false);
    }
    compile_multi_track(project, gain_db, preview, false)
}

/// Compile only the audio side of the same mix, with black video sources.
/// The monitor's continuous audio master and the normalize measurement map
/// `[aout]`; rendering the real video (keyed crops included) to a nullsink was
/// the dominant cost of a full preview build.
pub fn compile_audio_only(
    project: &Project,
    gain_db: Option<f64>,
) -> Result<ExportPlan, CompileError> {
    let flat = flattened_project(project)?;
    let project = flat.as_ref();
    // The audio master is the unmuted audio mix; a muted video track simply
    // contributes nothing. Only an all-muted project with no audio track has
    // nothing to render.
    if project.timeline.video_tracks().all(|t| t.muted) && !has_audio_track_material(project) {
        return Err(CompileError::AllMuted);
    }
    let video_count = project.timeline.video_tracks().count();
    let audio_count = project.timeline.audio_tracks().count();
    let has_graph_only = has_matte(project)
        || project.timeline.tracks.iter().any(|t| {
            t.segments.iter().any(|s| {
                matches!(
                    s,
                    Segment::Transition(_)
                        | Segment::Text(_)
                        | Segment::Adjustment(_)
                        | Segment::Sequence(_)
                )
            })
        });
    if video_count <= 1
        && audio_count == 0
        && !has_graph_only
        && project.audio_source == nle_core::AudioSource::Mix
    {
        return compile_single_video(project, gain_db, true, true);
    }
    compile_multi_track(project, gain_db, true, true)
}

#[cfg(test)]
mod tests;
