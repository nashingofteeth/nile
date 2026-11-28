//! The project file: media pool + timeline, serialized as JSON (the EDL).
//!
//! Times are exact rationals serialized as "n/d" strings; positions never
//! drift no matter how many times you edit.

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::annotation::{Anchor, Annotation, AnnotationKind, SourceRef};
use crate::expect::Expectation;
use crate::group::{MediaGroup, MediaPart};
use crate::media::RawProbe;
use crate::provenance::Provenance;
use crate::time::{Seconds, format_seconds, rational_ser};
use crate::timeline::{Segment, Timeline, TimelineError, TrackKind};
use crate::timemap::{TimeMap, TimeMapError};

mod id;
mod sequence;

use self::id::{id_has_room, next_id};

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

/// Does `expect` name asset `id` among its selectors? The `cam`, `absent`
/// and `no_sliver` payloads are the ones with an asset subject; a group
/// selector reaches its assets through [`expectation_names_group`], not here.
fn expectation_names_asset(expect: &Expectation, id: u32) -> bool {
    match expect {
        Expectation::Cam { asset, .. }
        | Expectation::Absent { asset, .. }
        | Expectation::NoSliver { asset, .. } => *asset == Some(id),
        Expectation::SubjectInFrame { asset, .. } => *asset == id,
        _ => false,
    }
}

/// Does `expect` name media group `id` among its selectors? Only `cam` and
/// `absent` take a group; `no_sliver` filters by asset alone.
fn expectation_names_group(expect: &Expectation, id: u32) -> bool {
    match expect {
        Expectation::Cam { group, .. } | Expectation::Absent { group, .. } => *group == Some(id),
        _ => false,
    }
}

impl Project {
    pub fn load(path: &Path) -> Result<Self, ProjectError> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ProjectError::NotFound(path.to_path_buf()));
            }
            Err(e) => return Err(e.into()),
        };
        let project: Project = serde_json::from_str(&text)?;
        if project.version != PROJECT_VERSION {
            return Err(ProjectError::Version(project.version));
        }
        project.validate()?;
        Ok(project)
    }

    /// Atomic save: write a temp file in the same directory, then rename
    /// over the target. A crash mid-write can't corrupt the project.
    ///
    /// Validates first, so the writer itself guarantees a loadable file (a
    /// raw `Project::save` cannot be the one path around the load checks).
    /// A symlinked project is an alias, not a second project: resolve the link
    /// first so the rename updates the real file and the link survives (a
    /// rename over the link would replace the link with a regular file). The
    /// fallback keeps `init`'s not-yet-created path lexical.
    pub fn save(&self, path: &Path) -> Result<(), ProjectError> {
        self.validate()?;
        let real = std::fs::canonicalize(path).ok();
        let path = real.as_deref().unwrap_or(path);
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let tmp = NamedTempFile::new_in(dir)?;
        tmp.as_file().write_all(json.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn group(&self, id: u32) -> Option<&MediaGroup> {
        self.groups.iter().find(|group| group.id == id)
    }

    /// Timeline → group time for one track/asset/group. The per-asset clip map
    /// is composed with the group's file→group map, so gaps in either axis and
    /// speed changes stay exact. A missing sequence, track or group is `None`.
    pub fn group_time_map(
        &self,
        sequence: u32,
        track: usize,
        group: u32,
        asset: u32,
    ) -> Result<TimeMap, ProjectError> {
        let sequence = self
            .sequence(sequence)
            .ok_or(ProjectError::SequenceNotFound(sequence))?;
        let track = sequence
            .timeline
            .track(track)
            .ok_or(ProjectError::TrackNotFound(track))?;
        let group = self
            .group(group)
            .ok_or(ProjectError::GroupNotFound(group))?;
        let timeline = TimeMap::from_track_for_asset(track, asset)?;
        let file = group.asset_map(asset)?;
        Ok(timeline.compose(&file)?)
    }

    /// Remove a media group by id, returning it.
    pub fn remove_group(&mut self, id: u32) -> Result<MediaGroup, ProjectError> {
        let annotations = self.group_annotation_usage(id);
        if !annotations.is_empty() {
            return Err(ProjectError::GroupInAnnotation(id, annotations));
        }
        let pos = self
            .groups
            .iter()
            .position(|group| group.id == id)
            .ok_or(ProjectError::GroupNotFound(id))?;
        Ok(self.groups.remove(pos))
    }

    /// The id the next [`Project::add_group`] will use.
    fn next_group_id(&self) -> Result<u32, ProjectError> {
        next_id("group", self.groups.iter().map(|group| group.id))
    }

    /// Ordered parts for already-pooled `paths`: argument order, cumulative
    /// group starts, zero file offsets. One constructor for every caller
    /// (`nile import --group` and the EDL/OTIO importers), so the ingest paths
    /// cannot disagree. A repeated asset or an unknown duration is refused;
    /// the id in the error is the group that would have been created.
    pub fn group_parts(&self, paths: &[PathBuf]) -> Result<Vec<MediaPart>, ProjectError> {
        let id = self.next_group_id()?;
        let mut parts = Vec::with_capacity(paths.len());
        let mut start = Seconds::from_integer(0);
        let mut seen = HashSet::new();
        for (index, path) in paths.iter().enumerate() {
            let asset = self.asset_by_path(path).ok_or_else(|| {
                ProjectError::Group(
                    id,
                    format!("part {index}: {} is not pooled", path.display()),
                )
            })?;
            if !seen.insert(asset.id) {
                return Err(ProjectError::Group(
                    id,
                    format!("part {index}: {} is listed twice", path.display()),
                ));
            }
            let duration = asset.duration().ok_or_else(|| {
                ProjectError::Group(
                    id,
                    format!("part {index}: {} has no known duration", path.display()),
                )
            })?;
            parts.push(MediaPart {
                asset: asset.id,
                group_start: start,
                file_start: Seconds::from_integer(0),
                duration,
            });
            start += duration;
        }
        Ok(parts)
    }

    /// Add a logical media group and return its id.
    /// Model-only group creation. A front-end must add a `Document` wrapper
    /// that bumps the revision and records history before exposing this.
    pub fn add_group(
        &mut self,
        name: impl Into<String>,
        parts: Vec<MediaPart>,
    ) -> Result<u32, ProjectError> {
        let id = self.next_group_id()?;
        let group = MediaGroup::new(id, name, parts);
        self.validate_group(&group)?;
        self.groups.push(group);
        Ok(id)
    }

    fn validate_group(&self, group: &MediaGroup) -> Result<(), ProjectError> {
        if group.parts.is_empty() {
            return Err(ProjectError::Group(group.id, "has no parts".to_string()));
        }
        let mut previous_end = Seconds::from_integer(0);
        let mut file_parts: Vec<(u32, Seconds, Seconds, usize)> = Vec::new();
        for (part_index, part) in group.parts.iter().enumerate() {
            let asset = self.asset(part.asset).ok_or_else(|| {
                ProjectError::Group(
                    group.id,
                    format!("part {part_index}: asset #{} is not pooled", part.asset),
                )
            })?;
            if part.group_start < Seconds::from_integer(0)
                || part.file_start < Seconds::from_integer(0)
                || part.duration <= Seconds::from_integer(0)
            {
                return Err(ProjectError::Group(
                    group.id,
                    format!("part {part_index}: invalid time or duration"),
                ));
            }
            let group_end = part.group_end().ok_or_else(|| {
                ProjectError::Group(group.id, format!("part {part_index}: group time overflow"))
            })?;
            let file_end = part.file_end().ok_or_else(|| {
                ProjectError::Group(group.id, format!("part {part_index}: file time overflow"))
            })?;
            if let Some(duration) = asset.duration()
                && file_end > duration
            {
                return Err(ProjectError::Group(
                    group.id,
                    format!(
                        "part {part_index}: reads to {} s past the {duration} s asset",
                        format_seconds(&file_end)
                    ),
                ));
            }
            if part_index > 0 && part.group_start < previous_end {
                return Err(ProjectError::Group(
                    group.id,
                    format!("part {part_index}: overlaps the previous part"),
                ));
            }
            previous_end = group_end;
            file_parts.push((part.asset, part.file_start, file_end, part_index));
        }
        file_parts.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        for pair in file_parts.windows(2) {
            if pair[0].0 == pair[1].0 && pair[0].2 > pair[1].1 {
                return Err(ProjectError::Group(
                    group.id,
                    format!(
                        "parts {} and {} overlap in asset #{} file time",
                        pair[0].3, pair[1].3, pair[0].0
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Structural sanity of the whole project.
    pub fn validate(&self) -> Result<(), ProjectError> {
        if self.sequences.is_empty() {
            return Err(ProjectError::NoSequences);
        }
        for (i, sequence) in self.sequences.iter().enumerate() {
            id_has_room("sequence", sequence.id)?;
            if self.sequences[..i]
                .iter()
                .any(|other| other.id == sequence.id)
            {
                return Err(ProjectError::SequenceDuplicate(sequence.id));
            }
        }
        if self.sequence(self.active).is_none() {
            return Err(ProjectError::SequenceNotFound(self.active));
        }
        for asset in &self.media {
            id_has_room("asset", asset.id)?;
        }
        for (i, group) in self.groups.iter().enumerate() {
            id_has_room("group", group.id)?;
            if self.groups[..i].iter().any(|other| other.id == group.id) {
                return Err(ProjectError::Group(group.id, "duplicated id".to_string()));
            }
            self.validate_group(group)?;
        }
        for (i, annotation) in self.annotations.iter().enumerate() {
            id_has_room("annotation", annotation.id)?;
            if self.annotations[..i]
                .iter()
                .any(|other| other.id == annotation.id)
            {
                return Err(ProjectError::Annotation(
                    annotation.id,
                    "duplicated id".to_string(),
                ));
            }
            self.validate_annotation(annotation)?;
        }
        for sequence in &self.sequences {
            if let SequenceOrigin::Derived { from, .. } = sequence.origin
                && self.sequence(from).is_none()
            {
                return Err(ProjectError::SequenceNotFound(from));
            }
            if sequence
                .fps
                .is_some_and(|fps| fps <= Seconds::from_integer(0))
            {
                return Err(ProjectError::NonPositiveFps(sequence.id));
            }
            if sequence
                .video
                .as_ref()
                .is_some_and(|video| video.width == 0 || video.height == 0)
            {
                return Err(ProjectError::ZeroCanvas(sequence.id));
            }
            sequence
                .audio
                .validate()
                .map_err(|why| ProjectError::SequenceAudio(sequence.id, why))?;
            sequence.timeline.validate()?;
            // Clip and transition ids share one space per sequence
            // (`next_clip_id`); a duplicate would make `--clip` and every
            // id-addressed action ambiguous. One inserting pass keeps
            // validation O(segments) on load, save and every history apply.
            let mut segment_ids = HashSet::new();
            for track in &sequence.timeline.tracks {
                for seg in &track.segments {
                    match seg {
                        Segment::Gap(_) => {}
                        Segment::Clip(clip) => {
                            id_has_room("clip", clip.id)?;
                            if !segment_ids.insert(clip.id) {
                                return Err(ProjectError::SegmentDuplicate(sequence.id, clip.id));
                            }
                            let asset = self.pooled(clip.asset)?;
                            // A clip must carry the track's kind of stream, or
                            // export can't build the graph (an audio-only asset on
                            // a video track failed deep inside ffmpeg; a video-only
                            // asset on an audio track exported silence).
                            if let Some(reason) = asset.wrong_kind(track.kind) {
                                return Err(ProjectError::Asset(clip.asset, reason));
                            }
                        }
                        // A transition owns its source spans too, so its assets
                        // must be pooled exactly like a clip's (`remove_asset`
                        // already refuses to strand one) — and carry picture: the
                        // export's xfade reads `[input:v]`, so an audio-only side
                        // would only fail inside ffmpeg.
                        Segment::Transition(tr) => {
                            // Clips and transitions share one segment id
                            // space (`next_clip_id`), so both report `clip`.
                            id_has_room("clip", tr.id)?;
                            if !segment_ids.insert(tr.id) {
                                return Err(ProjectError::SegmentDuplicate(sequence.id, tr.id));
                            }
                            for side in [&tr.a, &tr.b] {
                                if let Some(asset_id) = side.asset() {
                                    let asset = self.pooled(asset_id)?;
                                    if asset.wrong_kind(TrackKind::Video).is_some() {
                                        return Err(ProjectError::Asset(
                                            asset_id,
                                            format!(
                                                "{} has no video stream — a transition side needs picture",
                                                asset.path.display()
                                            ),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The pooled asset with `id`, or the error `validate` reports.
    fn pooled(&self, id: u32) -> Result<&Asset, ProjectError> {
        self.media
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| ProjectError::Asset(id, "not in the media pool".into()))
    }

    /// Add an asset, or return the existing one. Returns `(id, was_new)`.
    ///
    /// The pool is an id family like any other: `u32::MAX` is reserved, so a
    /// pool already holding `u32::MAX - 1` refuses a new asset with
    /// [`ProjectError::IdExhausted`] instead of wrapping, saturating or
    /// panicking. A path already pooled is still a successful no-op.
    pub fn add_asset(
        &mut self,
        path: PathBuf,
        probe: RawProbe,
    ) -> Result<(u32, bool), ProjectError> {
        if let Some(a) = self.media.iter().find(|a| a.path == path) {
            return Ok((a.id, false));
        }
        let id = self.next_asset_id()?;
        self.media.push(Asset { id, path, probe });
        Ok((id, true))
    }

    pub fn asset(&self, id: u32) -> Option<&Asset> {
        self.media.iter().find(|a| a.id == id)
    }

    pub fn asset_by_path(&self, path: &Path) -> Option<&Asset> {
        self.media.iter().find(|a| a.path == path)
    }

    /// `(sequence id, segment id)` pairs for every clip or transition that
    /// references asset `id`. Segment ids are only unique within a sequence,
    /// so protocol clients need the qualifier.
    pub fn asset_usage_scoped(&self, id: u32) -> Vec<(u32, u32)> {
        let mut used = Vec::new();
        for sequence in &self.sequences {
            for track in &sequence.timeline.tracks {
                for segment in &track.segments {
                    match segment {
                        Segment::Clip(c) if c.asset == id => used.push((sequence.id, c.id)),
                        // A transition owns its source spans, so it uses the
                        // asset too — otherwise `remove_asset` would drop it
                        // out from under the transition.
                        Segment::Transition(t)
                            if t.a.asset() == Some(id) || t.b.asset() == Some(id) =>
                        {
                            used.push((sequence.id, t.id));
                        }
                        _ => {}
                    }
                }
            }
        }
        used
    }

    /// Segment ids across every sequence that reference asset `id`. Flat
    /// because the in-model consumers (`remove_asset`, the TUI) only need to
    /// know whether anything uses it.
    pub fn asset_usage(&self, id: u32) -> Vec<u32> {
        self.asset_usage_scoped(id)
            .into_iter()
            .map(|(_, segment)| segment)
            .collect()
    }

    /// Group ids that reference asset `id`.
    pub fn asset_group_usage(&self, id: u32) -> Vec<u32> {
        self.groups
            .iter()
            .filter(|group| group.parts.iter().any(|part| part.asset == id))
            .map(|group| group.id)
            .collect()
    }

    /// Remove an asset from the pool. Refuses while any clip or media group
    /// references it (the caller lists the clips/groups); nothing is silently
    /// left dangling.
    pub fn remove_asset(&mut self, id: u32) -> Result<Asset, ProjectError> {
        let used = self.asset_usage(id);
        if !used.is_empty() {
            return Err(ProjectError::AssetInUse(id, used));
        }
        let groups = self.asset_group_usage(id);
        if !groups.is_empty() {
            return Err(ProjectError::AssetInGroup(id, groups));
        }
        let annotations = self.asset_annotation_usage(id);
        if !annotations.is_empty() {
            return Err(ProjectError::AssetInAnnotation(id, annotations));
        }
        let pos = self
            .media
            .iter()
            .position(|a| a.id == id)
            .ok_or(ProjectError::AssetNotFound(id))?;
        Ok(self.media.remove(pos))
    }

    /// The annotation with `id`.
    pub fn annotation(&self, id: u32) -> Option<&Annotation> {
        self.annotations.iter().find(|a| a.id == id)
    }

    /// The clip with `id` in `sequence`, across every track.
    fn sequence_clip(&self, sequence: u32, id: u32) -> Option<&crate::timeline::Clip> {
        self.sequence(sequence)?
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
            .find_map(|segment| match segment {
                crate::timeline::Segment::Clip(clip) if clip.id == id => Some(clip),
                _ => None,
            })
    }

    /// A timeline anchor's absolute span in `sequence`, or `None` for a
    /// source anchor or a range whose endpoints no longer resolve.
    pub fn annotation_span(&self, annotation: &Annotation) -> Option<(Seconds, Seconds)> {
        let Anchor::Timeline { start, end } = &annotation.anchor else {
            return None;
        };
        let sequence = self.sequence(annotation.sequence)?;
        let start =
            crate::timeline::clip_position(&sequence.timeline.tracks, start.clip, start.source)?;
        let end = crate::timeline::clip_position(&sequence.timeline.tracks, end.clip, end.source)?;
        (start <= end).then_some((start, end))
    }

    /// Annotations scoped to `sequence`, in project order.
    pub fn annotations_for(&self, sequence: u32) -> impl Iterator<Item = &Annotation> + '_ {
        self.annotations
            .iter()
            .filter(move |annotation| annotation.sequence == sequence)
    }

    /// Replace one sequence's annotations, leaving every other sequence (and
    /// its relative order) in place. Undo snapshots are sequence-scoped, so a
    /// write on one sequence can never invalidate another stack's entry.
    pub(crate) fn replace_annotations(&mut self, sequence: u32, annotations: Vec<Annotation>) {
        let first = self
            .annotations
            .iter()
            .position(|annotation| annotation.sequence == sequence);
        self.annotations
            .retain(|annotation| annotation.sequence != sequence);
        let at = first
            .unwrap_or(self.annotations.len())
            .min(self.annotations.len());
        self.annotations.splice(at..at, annotations);
    }

    /// Annotation ids that anchor directly to asset `id`, or whose expectation
    /// names it as a check selector.
    pub fn asset_annotation_usage(&self, id: u32) -> Vec<u32> {
        self.annotations
            .iter()
            .filter(|a| {
                matches!(
                    &a.anchor,
                    Anchor::Source {
                        source: SourceRef::Asset { id: asset },
                        ..
                    } if *asset == id
                ) || matches!(
                    &a.kind,
                    AnnotationKind::Expectation { expect } if expectation_names_asset(expect, id)
                )
            })
            .map(|a| a.id)
            .collect()
    }

    /// Annotation ids that anchor to media group `id`, or whose expectation
    /// names it as a check selector.
    pub fn group_annotation_usage(&self, id: u32) -> Vec<u32> {
        self.annotations
            .iter()
            .filter(|a| {
                matches!(
                    &a.anchor,
                    Anchor::Source {
                        source: SourceRef::Group { id: group },
                        ..
                    } if *group == id
                ) || matches!(
                    &a.kind,
                    AnnotationKind::Expectation { expect } if expectation_names_group(expect, id)
                )
            })
            .map(|a| a.id)
            .collect()
    }

    /// Add an annotation to `sequence`, returning its project-wide id.
    pub fn add_annotation(
        &mut self,
        sequence: u32,
        kind: AnnotationKind,
        anchor: Anchor,
        provenance: Provenance,
    ) -> Result<u32, ProjectError> {
        let id = self.next_annotation_id()?;
        let annotation = Annotation {
            id,
            sequence,
            kind,
            anchor,
            provenance,
            status: crate::annotation::AnnotationStatus::Open,
        };
        self.validate_annotation(&annotation)?;
        self.annotations.push(annotation);
        Ok(id)
    }

    /// Remove an annotation, returning it.
    pub fn remove_annotation(&mut self, id: u32) -> Result<Annotation, ProjectError> {
        let pos = self
            .annotations
            .iter()
            .position(|a| a.id == id)
            .ok_or(ProjectError::AnnotationNotFound(id))?;
        Ok(self.annotations.remove(pos))
    }

    /// Mark an annotation resolved. Returns whether anything changed.
    pub fn resolve_annotation(&mut self, id: u32) -> Result<bool, ProjectError> {
        let annotation = self
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(ProjectError::AnnotationNotFound(id))?;
        if annotation.status == crate::annotation::AnnotationStatus::Resolved {
            return Ok(false);
        }
        annotation.status = crate::annotation::AnnotationStatus::Resolved;
        Ok(true)
    }

    fn next_annotation_id(&self) -> Result<u32, ProjectError> {
        next_id("annotation", self.annotations.iter().map(|a| a.id))
    }

    fn validate_annotation(&self, annotation: &Annotation) -> Result<(), ProjectError> {
        if self.sequence(annotation.sequence).is_none() {
            return Err(ProjectError::Annotation(
                annotation.id,
                format!("sequence #{} not found", annotation.sequence),
            ));
        }
        if let AnnotationKind::Note { text } = &annotation.kind
            && text.trim().is_empty()
        {
            return Err(ProjectError::Annotation(
                annotation.id,
                "a note needs text".to_string(),
            ));
        }
        if let AnnotationKind::Expectation { expect } = &annotation.kind {
            // An expectation is checked against output frames, which only a
            // timeline anchor resolves to; a source anchor would have no
            // render range to judge.
            if matches!(annotation.anchor, Anchor::Source { .. }) {
                return Err(ProjectError::Annotation(
                    annotation.id,
                    "an expectation must be anchored to a timeline range, not a source time"
                        .to_string(),
                ));
            }
            if let Some(reason) = expect.validation_error() {
                return Err(ProjectError::Annotation(annotation.id, reason.to_string()));
            }
            // A selector names a project object by id; a hand-edited file (or
            // a stale CLI argument) must not leave a check pointing at an
            // asset/group that no longer exists. Runs on add and on load.
            let check_asset = |asset: u32| {
                if self.asset(asset).is_none() {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("asset #{asset} not found"),
                    ));
                }
                Ok(())
            };
            let check_group = |group: u32| {
                if self.group(group).is_none() {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("media group #{group} not found"),
                    ));
                }
                Ok(())
            };
            match expect {
                Expectation::Cam { asset, group, .. }
                | Expectation::Absent { asset, group, .. } => {
                    if let Some(asset) = asset {
                        check_asset(*asset)?;
                    }
                    if let Some(group) = group {
                        check_group(*group)?;
                    }
                }
                Expectation::NoSliver { asset, .. } => {
                    if let Some(asset) = asset {
                        check_asset(*asset)?;
                    }
                }
                Expectation::SubjectInFrame { asset, .. } => check_asset(*asset)?,
                Expectation::CropStable { .. }
                | Expectation::WorkInFrame { .. }
                | Expectation::WordsComplete { .. } => {}
            }
        }
        match &annotation.anchor {
            Anchor::Timeline { start, end } => {
                let points = [(start, false), (end, start != end)];
                for (point, closed) in points {
                    let clip = self
                        .sequence_clip(annotation.sequence, point.clip)
                        .ok_or_else(|| {
                            ProjectError::Annotation(
                                annotation.id,
                                format!(
                                    "clip #{} not found in sequence #{}",
                                    point.clip, annotation.sequence
                                ),
                            )
                        })?;
                    let inside = if closed {
                        point.source <= clip.asset_out
                    } else {
                        point.source < clip.asset_out
                    };
                    if point.source < clip.asset_in || !inside {
                        return Err(ProjectError::Annotation(
                            annotation.id,
                            format!(
                                "clip #{} has no media at {}",
                                point.clip,
                                format_seconds(&point.source)
                            ),
                        ));
                    }
                }
                if self.annotation_span(annotation).is_none() {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        "timeline range ends before it starts".to_string(),
                    ));
                }
            }
            Anchor::Source { source, time } => {
                if *time < Seconds::from_integer(0) {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("negative source time {}", format_seconds(time)),
                    ));
                }
                let (asset, file_time) = match source {
                    SourceRef::Asset { id } => (*id, *time),
                    SourceRef::Group { id } => {
                        let group = self.group(*id).ok_or(ProjectError::GroupNotFound(*id))?;
                        group.group_time(time).ok_or_else(|| {
                            ProjectError::Annotation(
                                annotation.id,
                                format!("group #{} has no media at {}", id, format_seconds(time)),
                            )
                        })?
                    }
                };
                let asset = self.pooled(asset)?;
                if !asset.duration().is_some_and(|end| file_time < end) {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!(
                            "asset #{} has no media at {}",
                            asset.id,
                            format_seconds(&file_time)
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    fn next_asset_id(&self) -> Result<u32, ProjectError> {
        next_id("asset", self.media.iter().map(|a| a.id))
    }
}

/// A structural before/after diff for previews. Actions cannot add or
/// remove a sequence today, but the fields keep the type useful if they do.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProjectDiff {
    pub sequences: Vec<SequenceDiff>,
    pub sequences_added: Vec<u32>,
    pub sequences_removed: Vec<u32>,
    pub assets_added: Vec<u32>,
    pub assets_removed: Vec<u32>,
    pub assets_changed: Vec<u32>,
    pub annotations_added: Vec<u32>,
    pub annotations_removed: Vec<u32>,
    pub annotations_changed: Vec<u32>,
}

impl ProjectDiff {
    pub fn is_empty(&self) -> bool {
        self.sequences.is_empty()
            && self.sequences_added.is_empty()
            && self.sequences_removed.is_empty()
            && self.assets_added.is_empty()
            && self.assets_removed.is_empty()
            && self.assets_changed.is_empty()
            && self.annotations_added.is_empty()
            && self.annotations_removed.is_empty()
            && self.annotations_changed.is_empty()
    }
}

/// One sequence that changed. Only differing tracks are listed, and added or
/// removed tracks are reported by index.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SequenceDiff {
    pub id: u32,
    pub settings_changed: bool,
    pub tracks_added: Vec<usize>,
    pub tracks_removed: Vec<usize>,
    pub tracks: Vec<TrackDiff>,
}

/// One track whose kind, mute flag, or segments changed.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackDiff {
    pub index: usize,
    pub before_segments: usize,
    pub after_segments: usize,
    pub segments_changed: bool,
    pub kind_changed: bool,
    pub muted_changed: bool,
}

impl Project {
    /// Compare two project snapshots for `action.preview`. The comparison is
    /// structural: sequence settings, track topology/mute/kind, and the media
    /// pool. It deliberately ignores `revision` and `playhead`, which are
    /// session bookkeeping rather than the edit's content.
    pub fn diff(&self, after: &Project) -> ProjectDiff {
        let mut diff = ProjectDiff::default();
        for before in &self.sequences {
            match after.sequence(before.id) {
                Some(after) => {
                    let mut sequence = SequenceDiff {
                        id: before.id,
                        settings_changed: before.name != after.name
                            || before.fps != after.fps
                            || before.video != after.video
                            || before.audio != after.audio,
                        ..Default::default()
                    };
                    let before_tracks = &before.timeline.tracks;
                    let after_tracks = &after.timeline.tracks;
                    let common = before_tracks.len().min(after_tracks.len());
                    for i in 0..common {
                        let b = &before_tracks[i];
                        let a = &after_tracks[i];
                        if b != a {
                            sequence.tracks.push(TrackDiff {
                                index: i,
                                before_segments: b.segments.len(),
                                after_segments: a.segments.len(),
                                segments_changed: b.segments != a.segments,
                                kind_changed: b.kind != a.kind,
                                muted_changed: b.muted != a.muted,
                            });
                        }
                    }
                    sequence.tracks_removed.extend(common..before_tracks.len());
                    sequence.tracks_added.extend(common..after_tracks.len());
                    if sequence.settings_changed
                        || !sequence.tracks_added.is_empty()
                        || !sequence.tracks_removed.is_empty()
                        || !sequence.tracks.is_empty()
                    {
                        diff.sequences.push(sequence);
                    }
                }
                None => diff.sequences_removed.push(before.id),
            }
        }
        for after in &after.sequences {
            if self.sequence(after.id).is_none() {
                diff.sequences_added.push(after.id);
            }
        }

        let before_assets: std::collections::BTreeMap<u32, &Asset> =
            self.media.iter().map(|a| (a.id, a)).collect();
        let after_assets: std::collections::BTreeMap<u32, &Asset> =
            after.media.iter().map(|a| (a.id, a)).collect();
        for (id, asset) in &before_assets {
            match after_assets.get(id) {
                Some(after) if *asset != *after => diff.assets_changed.push(*id),
                Some(_) => {}
                None => diff.assets_removed.push(*id),
            }
        }
        for id in after_assets.keys() {
            if !before_assets.contains_key(id) {
                diff.assets_added.push(*id);
            }
        }

        let before_annotations: std::collections::BTreeMap<u32, &Annotation> =
            self.annotations.iter().map(|a| (a.id, a)).collect();
        let after_annotations: std::collections::BTreeMap<u32, &Annotation> =
            after.annotations.iter().map(|a| (a.id, a)).collect();
        for (id, annotation) in &before_annotations {
            match after_annotations.get(id) {
                Some(after) if *annotation != *after => diff.annotations_changed.push(*id),
                Some(_) => {}
                None => diff.annotations_removed.push(*id),
            }
        }
        for id in after_annotations.keys() {
            if !before_annotations.contains_key(id) {
                diff.annotations_added.push(*id);
            }
        }
        diff
    }
}

#[cfg(test)]
mod tests;
