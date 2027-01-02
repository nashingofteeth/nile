//! The project file: media pool + timeline, serialized as JSON (the EDL).
//!
//! Times are exact rationals serialized as "n/d" strings; positions never
//! drift no matter how many times you edit.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::annotation::Annotation;
use crate::group::MediaGroup;
use crate::jobs::ExportPreset;
use crate::media::RawProbe;
use crate::time::{Seconds, format_seconds, rational_ser};
use crate::timeline::{MAX_TIMELINE_SECONDS, Timeline, TimelineError, TrackKind};
use crate::timemap::TimeMapError;

mod annotation;
mod asset;
mod audio_source;
mod canvas;
mod diff;
mod fit;
mod group;
mod id;
mod invariants;
mod sequence;
mod track_no;
mod validate;

pub use audio_source::AudioSource;
pub use canvas::CanvasPreset;
pub use diff::{ProjectDiff, SequenceDiff, TrackDiff};
pub use fit::Fit;
pub use id::{LinkId, SegmentId, SegmentIdError};
pub use invariants::InvariantError;
pub(crate) use invariants::{check_track_transitions, check_transition_at};
pub use sequence::{PresetChoice, SequenceCursor};
pub use track_no::TrackNo;

/// Project file format version. No migration path is kept (see
/// README "Compatibility: none, by design"): old files are rejected,
/// never silently misread. v3 added the per-track `muted` flag;
/// v4 added the per-clip `speed` rate; v5 added the stored playhead;
/// v7 stores `crop` as percentages (scale/x/y) instead of pixel w/h/x/y;
/// v8 stores `crop` as per-edge percentage insets and `scale` as percentages;
/// v9 stores each transition side's effects (they render the neighbour);
/// v10 stores the monotonic model `revision`;
/// v11 moves fps/video/timeline/playhead onto one or more `Sequence`s;
/// v12 adds logical media groups; v13 adds annotations; v14 adds
/// clip-relative timeline anchors; v15 stores crop as a window; v16 adds
/// crop keyframes; v17 adds the `expectation` annotation payload (a typed
/// check a render must satisfy) and the CLI that writes and runs it;
/// v18 adds per-sequence audio-post settings (loudness normalization and
/// programme fades); v19 adds the subject-box analysis check payload;
/// v20 adds the per-sequence default export preset; v21 adds an optional
/// chapter title to marker annotations; v22 adds the sequence fit mode;
/// v23 adds the crop origin a split/trim-in advances instead of rewriting
/// keys; v24 adds optional crop-keyframe easing; v25 adds the per-sequence
/// audio source (mixed tracks or audio tracks only); v26 adds sequence-level
/// point markers (an `Anchor::Sequence` with an absolute timeline time);
/// v27 adds the per-track `sync` opt-out (the first video track is clamped on);
/// v28 adds `Segment::Text` (rendered titles on video tracks, with a typed style);
/// v29 generalizes effect keyframes (`Keyframe<P>` + per-effect `origin` for
/// every effect kind, not just `Crop`); v30 carries the dip transition's color
/// in `TransitionKind::Dip`; v31 adds `eq` temperature/tint/highlights/shadows;
/// v32 keeps a consumed clip's id on a full-fade `TransitionSource::Clip`;
/// v33 adds `Segment::Adjustment` (transparent effect layers over the lower
/// composite); v34 adds optional `Clip.link` ids for explicit link groups
/// (video+audio sync, multi-cam, audio+audio); v35 adds `Effect::Matte`
/// soft elliptical alpha masks with keyed windows and feather; v36 adds
/// `Effect::ImageMatte` luma image/bitmap masks with keyed paths; v37 adds
/// image-matte channel (luma/alpha) and invert options on base and keys;
/// v38 adds `Segment::Sequence` (nested-sequence references with exact trim
/// windows).
pub const PROJECT_VERSION: u32 = 38;

/// Validate a sequence frame rate: positive and small enough that a
/// full-length timeline's frame count still fits `i64`.
///
/// The old model accepted any positive `Seconds`, including rates where a
/// later `time * fps` crossed the exact-rational grid and panicked. The
/// ceiling is `i64::MAX / MAX_TIMELINE_SECONDS`, compared in `i128` so the
/// check itself cannot overflow.
pub(crate) fn check_sequence_fps(id: u32, fps: Seconds) -> Result<(), ProjectError> {
    if fps <= Seconds::from_integer(0) {
        return Err(ProjectError::NonPositiveFps(id));
    }
    let frames = i128::from(*fps.numer()) * i128::from(MAX_TIMELINE_SECONDS);
    let limit = i128::from(i64::MAX) * i128::from(*fps.denom());
    if frames > limit {
        return Err(ProjectError::FpsTooLarge(id));
    }
    Ok(())
}

/// Everything that can make a project file or edit invalid.
#[derive(Debug, Error)]
pub enum ProjectError {
    /// No project file at the requested path.
    #[error("no project at {0:?} — run `nile init` first")]
    NotFound(PathBuf),
    /// The underlying file could not be read or written.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The file is not valid JSON for the project schema.
    #[error("invalid project file: {0}")]
    Json(#[from] serde_json::Error),
    /// The file's [`PROJECT_VERSION`] differs from this build's.
    #[error(
        "project version {0} is not supported (this build reads v{expected}); \
         back up the file and either rebuild it or run `nile project migrate` \
         (v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37 files become v38; a v27 file is rebuild-only; a pre-v41 \
         history sidecar is backed up and reset)",
        expected = PROJECT_VERSION
    )]
    Version(u32),
    /// The timeline itself is inconsistent (overlaps, ids, …).
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    /// An asset failed validation; the string says why.
    #[error("asset #{0}: {1}")]
    Asset(u32, String),
    /// No asset with that id in the pool.
    #[error("asset #{0} not found")]
    AssetNotFound(u32),
    /// Two assets share an id in the pool.
    #[error("asset #{0} is duplicated")]
    AssetDuplicate(u32),
    /// Clips (or transitions) still reference the asset.
    #[error("asset #{0} is used by clip(s) {1:?} — remove them first")]
    AssetInUse(u32, Vec<u32>),
    /// A project must hold at least one sequence.
    #[error("project has no sequences")]
    NoSequences,
    /// The id family named by the first field was stored as zero.
    #[error("{0} id 0 is reserved; ids start at 1")]
    IdZero(&'static str),
    /// The id family named by the first field is exhausted at `u32::MAX - 1`.
    #[error("no {0} id left at #{1}")]
    IdExhausted(&'static str, u32),
    /// No sequence with that id.
    #[error("sequence #{0} not found")]
    SequenceNotFound(u32),
    /// A sequence name cannot be empty.
    #[error("a sequence name cannot be empty")]
    EmptySequenceName,
    /// Only a `Derived` sequence has a source to regenerate from or inherit
    /// an export tier from.
    #[error("sequence #{0} has no source sequence")]
    SequenceNotDerived(u32),
    /// A derived sequence carries edits a regeneration would discard.
    #[error("sequence #{0} has {1} manual edit(s) — pass --force to regenerate and discard them")]
    SequenceHasManualEdits(u32, u64),
    /// A derived sequence's recorded spec is unreadable; the string says why.
    #[error("sequence #{0} has an unreadable derive spec: {1}")]
    SequenceSpec(u32, String),
    /// Two sequences share an id.
    #[error("sequence #{0} is duplicated")]
    SequenceDuplicate(u32),
    /// A sequence is still referenced by a nested segment and cannot be removed.
    #[error("sequence #{0} is used by nested segment(s) {1:?} — remove them first")]
    SequenceInUse(u32, Vec<u32>),
    /// Two segments in one sequence share an id.
    #[error("sequence #{0}: segment #{1} is duplicated")]
    SegmentDuplicate(u32, u32),
    /// The first video track is the master and cannot opt out of sync.
    #[error("sequence #{0}: the first video track is the master and cannot set sync=false")]
    BaseTrackSync(u32),
    /// A sequence's stored playhead is negative (it cannot round-trip: the
    /// `"n/d"` field parses only a non-negative rational).
    #[error("sequence #{0} has a negative stored playhead")]
    NegativePlayhead(u32),
    /// A nested segment points at the sequence that contains it.
    #[error("sequence #{0}: nested segment #{1} references its own sequence")]
    NestedSelf(u32, u32),
    /// A nested segment references a sequence id not in the project.
    #[error("sequence #{0}: nested segment #{1} references missing sequence #{2}")]
    NestedTarget(u32, u32, u32),
    /// A nested segment closes a reference cycle through another sequence.
    #[error("sequence #{0}: nested segment #{1} reaches sequence #{2} again (cycle)")]
    NestedCycle(u32, u32, u32),
    /// A nested segment window is invalid or outside the referenced timeline.
    #[error("sequence #{0}: nested segment #{1}: {2}")]
    NestedWindow(u32, u32, String),
    /// A loaded or saved project violated a cross-cutting model invariant.
    #[error(transparent)]
    Invariant(#[from] InvariantError),
    /// A sequence's frame rate is zero or negative.
    #[error("sequence #{0} has a non-positive frame rate")]
    NonPositiveFps(u32),
    /// A sequence's frame rate is too large for a full timeline's frame grid.
    #[error("sequence #{0} has a frame rate above the supported maximum")]
    FpsTooLarge(u32),
    /// A sequence's output canvas is 0×N or N×0.
    #[error("sequence #{0} has a zero output canvas")]
    ZeroCanvas(u32),
    /// A sequence's audio-post settings are invalid; the string says why.
    #[error("sequence #{0}: {1}")]
    SequenceAudio(u32, String),
    /// No track at that 0-based index in the sequence.
    #[error("track #{0} not found")]
    TrackNotFound(usize),
    /// No media group with that id.
    #[error("media group #{0} not found")]
    GroupNotFound(u32),
    /// A media group's time map is invalid.
    #[error(transparent)]
    TimeMap(#[from] TimeMapError),
    /// A media group failed validation; the string says why.
    #[error("media group #{0}: {1}")]
    Group(u32, String),
    /// A clip link group failed validation; the string says why.
    #[error("sequence #{0}: link #{1}: {2}")]
    LinkGroup(u32, u32, String),
    /// Media groups still reference the asset.
    #[error(
        "asset #{0} is used by media group(s) {1:?} — remove or edit them first (nile group rm ID)"
    )]
    AssetInGroup(u32, Vec<u32>),
    /// No annotation with that id.
    #[error("annotation #{0} not found")]
    AnnotationNotFound(u32),
    /// An annotation failed validation; the string says why.
    #[error("annotation #{0}: {1}")]
    Annotation(u32, String),
    /// Annotations still reference the asset.
    #[error(
        "asset #{0} is used by annotation(s) {1:?} — remove them first (nile annotation rm ID)"
    )]
    AssetInAnnotation(u32, Vec<u32>),
    /// Annotations still reference the media group.
    #[error(
        "media group #{0} is used by annotation(s) {1:?} — remove them first (nile annotation rm ID)"
    )]
    GroupInAnnotation(u32, Vec<u32>),
}

/// Output sequence settings (set from the first clip, changeable later).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoSettings {
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
}

/// Audio post applied to the **mixed** programme at export (and to the
/// monitor's audio master). Defaults are off/zero, so a sequence that never
/// opts in renders exactly as before.
///
/// Normalization targets EBU R128 speech-first delivery: -16 LUFS integrated,
/// -1.5 dBTP true peak, LRA 11. Fades are clamped to the programme length at
/// export, so a fade longer than the timeline is harmless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// One-pass `loudnorm` on the final mix.
    pub normalize: bool,
    /// Programme fade-in duration; clamped to the timeline at export.
    /// Signed so a negative value reaches `validate` (invalid params on the
    /// wire) rather than failing as an unparseable rational string.
    #[serde(with = "rational_ser::signed")]
    pub fade_in: Seconds,
    /// Programme fade-out duration; clamped to the timeline at export.
    #[serde(with = "rational_ser::signed")]
    pub fade_out: Seconds,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            normalize: false,
            fade_in: Seconds::from_integer(0),
            fade_out: Seconds::from_integer(0),
        }
    }
}

impl AudioSettings {
    /// Does export need an audio-post stage? The fast path stays byte-identical
    /// when this is false.
    pub fn is_active(&self) -> bool {
        self.normalize
            || self.fade_in > Seconds::from_integer(0)
            || self.fade_out > Seconds::from_integer(0)
    }

    /// One-line human summary (`normalize off · fade-in 0 s · fade-out 0 s`).
    pub fn summary(&self) -> String {
        format!(
            "normalize {} · fade-in {} s · fade-out {} s",
            if self.normalize { "on" } else { "off" },
            format_seconds(&self.fade_in),
            format_seconds(&self.fade_out)
        )
    }

    /// Field-level validation shared by `Project::validate` and the write
    /// path: times are non-negative. (A fade longer than the timeline is
    /// clamped at export, not refused here — clips may arrive later.)
    fn validate(&self) -> Result<(), String> {
        let zero = Seconds::from_integer(0);
        if self.fade_in < zero || self.fade_out < zero {
            return Err("audio fades must be non-negative".to_string());
        }
        Ok(())
    }
}

/// One file in the media pool. `probe` is stored so the file never
/// needs re-probing — the project is self-describing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    /// Pool-wide id, unique across assets.
    pub id: u32,
    /// The media file this asset points at.
    pub path: PathBuf,
    /// Probe result captured at import time.
    pub probe: RawProbe,
}

/// Why a file with this probe can't go on a `kind` track, if it can't —
/// the one rule, used by [`Project::validate`] and by the import paths
/// (which check before pooling, so a refusal leaves no half-done import).
/// A probe with no streams at all is "unknown", not "absent".
pub fn wrong_kind(path: &Path, probe: &RawProbe, kind: TrackKind) -> Option<String> {
    let (need, other, ok) = match kind {
        TrackKind::Video => ("video", "an audio", probe.has_video()),
        TrackKind::Audio => ("audio", "a video", probe.has_audio()),
    };
    if (probe.has_video() || probe.has_audio()) && !ok {
        return Some(format!(
            "{} has no {need} stream — put it on {other} track instead",
            path.display()
        ));
    }
    None
}

/// The timeline length an image clip gets when it is added without an
/// explicit out-point. Trim/extend/speed edit it like any other clip.
pub const DEFAULT_STILL_SECONDS: i64 = 5;

impl Asset {
    /// A still image: the probe is an image demuxer (`image2`, `png_pipe`, …),
    /// so it has no source timeline. A clip's span is the chosen still
    /// length, the media clamp leaves it alone, and the graph loops the input
    /// (`-loop 1`).
    pub fn is_image(&self) -> bool {
        self.probe.is_image()
    }

    /// The probed duration, if the format reported one.
    pub fn duration(&self) -> Option<Seconds> {
        self.probe.duration()
    }

    /// The probed frame rate, if the format reported one.
    pub fn fps(&self) -> Option<Seconds> {
        self.probe.fps()
    }

    /// The probed video `(width, height)`, if the format reported a video
    /// stream.
    pub fn video_size(&self) -> Option<(u32, u32)> {
        self.probe.size()
    }

    /// See [`wrong_kind`].
    pub fn wrong_kind(&self, kind: TrackKind) -> Option<String> {
        wrong_kind(&self.path, &self.probe, kind)
    }
}

/// Where a sequence came from. A `Derived` origin records the source id and
/// the copy spec (`kind` plus any derive-time overrides); the snapshot is not
/// refreshed automatically, only by an explicit
/// [`Project::regenerate_sequence`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum SequenceOrigin {
    /// A sequence created directly, not derived from another.
    #[default]
    Root,
    /// A snapshot copied from another sequence.
    Derived {
        /// Id of the sequence this was derived from.
        from: u32,
        /// The derive spec (`kind` plus any fps/video overrides).
        spec: serde_json::Value,
    },
}

/// One editable timeline. A project may hold several (e.g. 16:9 and 9:16
/// deliverables); the active one is the session scope the front-ends edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    /// Sequence id, unique within the project.
    pub id: u32,
    /// Display name.
    #[serde(default)]
    pub name: String,
    /// Where the sequence came from (root or a derive).
    #[serde(default)]
    pub origin: SequenceOrigin,
    /// Count of manual edits applied to this sequence; regeneration refuses a
    /// derived sequence with a non-zero count unless forced.
    #[serde(default)]
    pub manual_edits: u64,
    /// Output frame rate — None until the first clip sets it.
    #[serde(default, with = "rational_ser::opt")]
    pub fps: Option<Seconds>,
    /// Output size — None until the first clip sets it.
    #[serde(default)]
    pub video: Option<VideoSettings>,
    /// The tracks and segments of this sequence.
    #[serde(default)]
    pub timeline: Timeline,
    /// Loudness/fade treatment of the mixed programme. Off/zero by default.
    #[serde(default)]
    pub audio: AudioSettings,
    /// Which tracks contribute sound: the full mix (embedded video audio
    /// plus audio tracks) or audio tracks only.
    #[serde(default)]
    pub audio_source: AudioSource,
    /// The default quality tier this sequence renders at. An explicit
    /// `--preset` still wins; missing reads as balanced.
    #[serde(default)]
    pub export_preset: ExportPreset,
    /// How clips are fitted to the output canvas. Missing reads as stretch,
    /// the historical behaviour.
    #[serde(default)]
    pub fit: Fit,
    /// The stored playhead for this sequence.
    #[serde(default, with = "rational_ser")]
    pub playhead: Seconds,
}

impl Sequence {
    /// A root sequence with an empty timeline, no fps/video yet, default
    /// audio post/export preset and the playhead at zero.
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            origin: SequenceOrigin::Root,
            manual_edits: 0,
            fps: None,
            video: None,
            timeline: Timeline::new(),
            audio: AudioSettings::default(),
            audio_source: AudioSource::default(),
            export_preset: ExportPreset::default(),
            fit: Fit::Stretch,
            playhead: Seconds::from_integer(0),
        }
    }
}

/// The whole project file: the shared media pool, sequences and annotations.
///
/// `Project` derefs to its active [`Sequence`], so edit paths read `fps`,
/// `timeline`, `video` and `playhead` without naming the sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Project file format — v3 is the segment model with multi-track
    /// (`Track.muted`). (v1/v2 files are not readable; the only v1/v2
    /// project was the regenerable demo.)
    version: u32,
    /// Monotonic model revision. Edits, pool/track changes, undo/redo and
    /// whole-project rebuilds bump it; playhead-only saves do not (a save
    /// whose clamp repaired the model does).
    #[serde(default)]
    pub revision: u64,
    /// The media pool is shared by every sequence.
    #[serde(default)]
    pub media: Vec<Asset>,
    /// Logical recordings assembled from ordered media parts.
    #[serde(default)]
    pub groups: Vec<MediaGroup>,
    /// Notes and markers, project-wide (the `sequence` field scopes each one).
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// One or more editable timelines.
    #[serde(default)]
    pub sequences: Vec<Sequence>,
    /// The active sequence id. `Deref` exposes its `fps`/`video`/`timeline`/
    /// `playhead` so existing edit paths stay sequence-agnostic.
    #[serde(default = "default_active")]
    active: u32,
}

fn default_active() -> u32 {
    1
}

impl Project {
    /// The serialized project schema version ([`PROJECT_VERSION`]).
    pub fn version(&self) -> u32 {
        self.version
    }

    /// A copy of this project whose active sequence has `timeline` in place
    /// of its stored one. The receiver is untouched, so renderers can flatten
    /// nested references into a throwaway project view without mutating the
    /// caller's model.
    pub fn with_active_timeline(&self, timeline: Timeline) -> Self {
        let mut copy = self.clone();
        copy.timeline = timeline;
        copy
    }
}

impl Deref for Project {
    type Target = Sequence;

    fn deref(&self) -> &Sequence {
        self.active_sequence()
    }
}

impl DerefMut for Project {
    fn deref_mut(&mut self) -> &mut Sequence {
        self.active_sequence_mut()
    }
}

impl Default for Project {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
