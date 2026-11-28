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
use crate::media::RawProbe;
use crate::time::{Seconds, format_seconds, rational_ser};
use crate::timeline::{Timeline, TimelineError, TrackKind};
use crate::timemap::TimeMapError;

mod annotation;
mod asset;
mod diff;
mod group;
mod id;
mod io;
mod sequence;
mod validate;

pub use diff::{ProjectDiff, SequenceDiff, TrackDiff};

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
/// programme fades); v19 adds the subject-box analysis check payload.
pub const PROJECT_VERSION: u32 = 19;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("project file {0:?} already exists (use --force to overwrite)")]
    Exists(PathBuf),
    #[error("no project at {0:?} — run `nile init` first")]
    NotFound(PathBuf),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("invalid project file: {0}")]
    Json(#[from] serde_json::Error),
    #[error("project version {0} is not supported (this build reads v{expected})", expected = PROJECT_VERSION)]
    Version(u32),
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error("asset #{0}: {1}")]
    Asset(u32, String),
    #[error("asset #{0} not found")]
    AssetNotFound(u32),
    #[error("asset #{0} is used by clip(s) {1:?} — remove them first")]
    AssetInUse(u32, Vec<u32>),
    #[error("project has no sequences")]
    NoSequences,
    #[error("no {0} id left at #{1}")]
    IdExhausted(&'static str, u32),
    #[error("sequence #{0} not found")]
    SequenceNotFound(u32),
    #[error("sequence #{0} is duplicated")]
    SequenceDuplicate(u32),
    #[error("sequence #{0}: segment #{1} is duplicated")]
    SegmentDuplicate(u32, u32),
    #[error("sequence #{0} has a non-positive frame rate")]
    NonPositiveFps(u32),
    #[error("sequence #{0} has a zero output canvas")]
    ZeroCanvas(u32),
    #[error("sequence #{0}: {1}")]
    SequenceAudio(u32, String),
    #[error("track #{0} not found")]
    TrackNotFound(usize),
    #[error("media group #{0} not found")]
    GroupNotFound(u32),
    #[error(transparent)]
    TimeMap(#[from] TimeMapError),
    #[error("media group #{0}: {1}")]
    Group(u32, String),
    #[error(
        "asset #{0} is used by media group(s) {1:?} — remove or edit them first (nile group rm ID)"
    )]
    AssetInGroup(u32, Vec<u32>),
    #[error("annotation #{0} not found")]
    AnnotationNotFound(u32),
    #[error("annotation #{0}: {1}")]
    Annotation(u32, String),
    #[error(
        "asset #{0} is used by annotation(s) {1:?} — remove them first (nile annotation rm ID)"
    )]
    AssetInAnnotation(u32, Vec<u32>),
    #[error(
        "media group #{0} is used by annotation(s) {1:?} — remove them first (nile annotation rm ID)"
    )]
    GroupInAnnotation(u32, Vec<u32>),
}

/// Output sequence settings (set from the first clip, changeable later).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoSettings {
    pub width: u32,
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
    #[serde(with = "rational_ser")]
    pub fade_in: Seconds,
    #[serde(with = "rational_ser")]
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
    pub id: u32,
    pub path: PathBuf,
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

impl Asset {
    pub fn duration(&self) -> Option<Seconds> {
        self.probe.duration()
    }

    pub fn fps(&self) -> Option<Seconds> {
        self.probe.fps()
    }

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
/// regenerated automatically.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum SequenceOrigin {
    #[default]
    Root,
    Derived {
        from: u32,
        spec: serde_json::Value,
    },
}

/// One editable timeline. A project may hold several (e.g. 16:9 and 9:16
/// deliverables); the active one is the session scope the front-ends edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub origin: SequenceOrigin,
    /// Count of manual edits applied to this sequence (derived sequences
    /// later use it to decide what can be regenerated).
    #[serde(default)]
    pub manual_edits: u64,
    /// Output frame rate — None until the first clip sets it.
    #[serde(default, with = "rational_ser::opt")]
    pub fps: Option<Seconds>,
    /// Output size — None until the first clip sets it.
    #[serde(default)]
    pub video: Option<VideoSettings>,
    #[serde(default)]
    pub timeline: Timeline,
    /// Loudness/fade treatment of the mixed programme. Off/zero by default.
    #[serde(default)]
    pub audio: AudioSettings,
    /// The stored playhead for this sequence.
    #[serde(default, with = "rational_ser")]
    pub playhead: Seconds,
}

impl Sequence {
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
            playhead: Seconds::from_integer(0),
        }
    }
}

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
