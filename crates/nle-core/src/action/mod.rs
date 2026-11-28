//! The action catalog: one enum per user action, one executor, three
//! front-ends.
//!
//! Keybinds (TUI), `:cmd` lines (TUI), and CLI subcommands all build the
//! same [`Action`] values and run them through [`run_action`]. Adding a
//! variant is a compile error in every front-end that forgets it — the
//! parity guarantee is the exhaustive `match`, not a checklist.
//!
//! Purity line: `Action` covers everything that mutates a [`Project`] or
//! its undo [`History`] from model state alone. Commands that need
//! processes (probe, export, detect, EDL/OTIO import) stay in the CLI crate
//! and speak to this module only through the values they construct.

use serde::{Deserialize, Serialize};

use crate::annotation::{Anchor, AnnotationKind, ClipPoint};
use crate::edit::{self, EditError, EditOp, History};
use crate::extend::Armed;
use crate::project::{Project, ProjectError};
use crate::time::{Seconds, checked_sub, frame_of, grid_time, secs_f64};
use crate::timeline::{
    Effect, Gap, MAX_TIMELINE_SECONDS, Segment, Track, TrackKind, TransitionKind,
};

/// Default crossfade length, in project frames.
pub const DEFAULT_TRANSITION_FRAMES: i64 = 12;

/// What an action addresses: the segment under a timeline position, a
/// clip by id (stable across edits), or a segment by index (as printed
/// by `nile show`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// The segment containing this timeline position, in seconds.
    At(f64),
    /// A clip by id (stable across edits).
    Clip(u32),
    /// A segment by 0-based index in the track.
    Segment(usize),
}

/// Which edge of a segment an extend works on. `In` is the left edge
/// (a clip's head, a gap's head), `Out` the right.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    /// The left edge (a clip's head, a gap's head).
    In,
    /// The right edge.
    Out,
}

/// How long an inserted gap is. `Seconds` resolves against the project's
/// frame rate at run time (the `:cmd`/CLI spelling `--dur` can't know it
/// at parse time).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapLen {
    /// A whole number of project frames.
    Frames(i64),
    /// An absolute length in seconds, snapped to the frame grid at run time.
    Seconds(f64),
}

/// How long a transition is or will be. `Percent` is a rate on an existing
/// blend: 50 = twice as long, 200 = half as long (100 = unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionLen {
    /// A whole number of project frames.
    Frames(i64),
    /// An absolute length in seconds.
    Seconds(f64),
    /// A rate on an existing blend's length (100 = unchanged).
    Percent(f64),
}

/// Every project-mutating action, addressed explicitly (no hidden
/// playhead): the shell gets the same handle on the timeline the TUI has.
///
/// The tagged form (`{"action": "split", …}`) is the wire spelling too:
/// `nle-protocol` sends catalog actions, not a parallel DTO, so a new
/// variant is immediately addressable over the protocol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Move the in-edge of the segment under `at` (`i`; `ripple` = `I`).
    TrimIn {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the edge, in seconds.
        at: f64,
        /// Slide the followers instead of leaving a gap.
        ripple: bool,
    },
    /// Move the out-edge (`o` / `O`).
    TrimOut {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the edge, in seconds.
        at: f64,
        /// Slide the followers instead of leaving a gap.
        ripple: bool,
    },
    /// Cut at `at` (`s`).
    Split {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the cut, in seconds.
        at: f64,
    },
    /// Insert a gap at `at` (`_`).
    InsertGap {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the insert, in seconds.
        at: f64,
        /// How long the gap is.
        len: GapLen,
    },
    /// Remove the addressed segment (`dd` = no ripple, `D` = ripple).
    Delete {
        /// 0-based track index.
        track: usize,
        /// Which segment to remove.
        target: Target,
        /// Ripple the removal (followers slide) instead of leaving a gap.
        ripple: bool,
    },
    /// Copy the addressed segment into the register (`yy`).
    Yank {
        /// 0-based track index.
        track: usize,
        /// Which segment to copy.
        target: Target,
    },
    /// Paste the register at `at` (`p` overwrites, `P` ripples). An
    /// explicit `segment` (media-pool insert, `nile add`) skips the
    /// register.
    Paste {
        /// 0-based track index.
        track: usize,
        /// Timeline position to paste at, in seconds.
        at: f64,
        /// Ripple-insert instead of overwriting.
        ripple: bool,
        /// A segment to insert directly instead of the register.
        segment: Option<Segment>,
    },
    /// Delete an inclusive range of whole segments (visual `d`).
    DeleteRange {
        /// 0-based track index.
        track: usize,
        /// First segment index in the range.
        start: usize,
        /// Last segment index in the range (inclusive).
        end: usize,
    },
    /// Copy an inclusive range of whole segments into the shared register
    /// (visual `y`).
    YankRange {
        /// 0-based track index.
        track: usize,
        /// First segment index in the range.
        start: usize,
        /// Last segment index in the range (inclusive).
        end: usize,
    },
    /// Ripple-insert the whole shared range at `at` (visual `p`; the range
    /// analogue of `P`).
    PasteRange {
        /// 0-based track index.
        track: usize,
        /// Timeline position to paste at, in seconds.
        at: f64,
    },
    /// Add a source-anchored note or marker (`:note`).
    AnnotationAdd {
        /// What the annotation points at.
        anchor: Anchor,
        /// Note or marker, with its text.
        kind: AnnotationKind,
    },
    /// Add a note or marker at a timeline position (`:annotation add
    /// --timeline`). The core resolves the clip under `at` to a clip-relative
    /// anchor, so a front-end needs no project access to build it.
    AnnotationAddAt {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the anchor, in seconds.
        at: f64,
        /// End of a range; absent (or equal to `at`) is a point. Serialized
        /// only when present so existing point payloads stay unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
        /// Note or marker, with its text.
        kind: AnnotationKind,
    },
    /// Add or replace a crop keyframe at a timeline position.
    CropKey {
        /// 0-based track index.
        track: usize,
        /// Id of the clip to key.
        clip: u32,
        /// Timeline position of the key, in seconds.
        at: f64,
        /// Crop window x, as a percentage of the source width.
        x: f64,
        /// Crop window y, as a percentage of the source height.
        y: f64,
        /// Crop window width, as a percentage of the source width.
        w: f64,
        /// Crop window height, as a percentage of the source height.
        h: f64,
    },
    /// Remove an annotation by id.
    AnnotationRemove {
        /// Id of the annotation.
        id: u32,
    },
    /// Mark an annotation resolved.
    AnnotationResolve {
        /// Id of the annotation.
        id: u32,
    },
    /// Retime a clip; the track ripples to fit (`R`, `:speed`). `rate` is the
    /// model rate (1 = normal); the front-ends take a percentage.
    SetSpeed {
        /// 0-based track index.
        track: usize,
        /// Id of the clip to retime.
        clip: u32,
        /// Playback rate as a rational (1 = normal).
        #[serde(with = "crate::time::rational_ser")]
        rate: Seconds,
    },
    /// Move one edge to `to` — the extend-mode commit (`e`/`E`).
    Extend {
        /// 0-based track index.
        track: usize,
        /// Which segment's edge to move.
        target: Target,
        /// The edge being moved.
        edge: Edge,
        /// Destination timeline position, in seconds.
        to: f64,
        /// Ripple the extension instead of absorbing neighbours.
        ripple: bool,
    },
    /// Add a crossfade at a boundary (`x`, `:transition`). On an existing
    /// blend the same command retimes it (frames/dur, or a `Percent` rate).
    Transition {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the boundary, in seconds.
        at: f64,
        /// Visual blend kind.
        kind: TransitionKind,
        /// How long the blend is, or its retime rate.
        len: TransitionLen,
    },
    /// Append an effect to a clip (`:effect`), or replace the one at `index`
    /// (the effects panel's edit gesture).
    AddEffect {
        /// 0-based track index.
        track: usize,
        /// Id of the target clip.
        clip: u32,
        /// The effect to add or install.
        effect: Effect,
        /// Replace the effect at this index instead of appending.
        index: Option<usize>,
    },
    /// Drop one effect from a clip (`:effect rm`).
    RemoveEffect {
        /// 0-based track index.
        track: usize,
        /// Id of the target clip.
        clip: u32,
        /// `None` = the last effect.
        index: Option<usize>,
    },
    /// Drop every effect from a clip (`:effect clear`).
    ClearEffects {
        /// 0-based track index.
        track: usize,
        /// Id of the target clip.
        clip: u32,
    },
    /// Drop sub-frame stumps and snap to the frame grid (`:purge`).
    /// Recorded as an undoable track-list change; a no-op records nothing.
    PurgeStumps {
        /// `None` = every track.
        track: Option<usize>,
    },
    /// Append a track (`:track add video|audio`).
    TrackAdd {
        /// Video or audio track.
        kind: TrackKind,
    },
    /// Toggle a track's mute flag (`:track mute [N]`).
    TrackMute {
        /// 0-based track index.
        track: usize,
    },
    /// Remove a track and its clips (`:track rm N`).
    /// Recorded as an undoable track-list change; removing an absent track is
    /// refused.
    TrackRm {
        /// 0-based track index.
        track: usize,
    },
    /// Remove an unused asset from the media pool (`nile media rm`);
    /// undoable like any edit.
    AssetRm {
        /// Id of the asset to remove.
        id: u32,
    },
    /// Step back one history entry (`u`, `:undo`).
    Undo,
    /// Re-apply the newest undone entry (`:redo`).
    Redo,
}

impl Action {
    /// The catalog's slot number. Every variant gets one, and a new
    /// variant fails to compile here until it has one — which is what lets
    /// the parity tests prove that *both* other spellings (the `:cmd`
    /// grammar and the CLI) cover the whole catalog.
    pub fn slot(&self) -> usize {
        match self {
            Action::TrimIn { .. } => 0,
            Action::TrimOut { .. } => 1,
            Action::Split { .. } => 2,
            Action::InsertGap { .. } => 3,
            Action::Delete { .. } => 4,
            Action::Yank { .. } => 5,
            Action::Paste { .. } => 6,
            Action::SetSpeed { .. } => 7,
            Action::Extend { .. } => 8,
            Action::PurgeStumps { .. } => 9,
            Action::TrackAdd { .. } => 10,
            Action::TrackMute { .. } => 11,
            Action::TrackRm { .. } => 12,
            Action::AssetRm { .. } => 13,
            Action::Undo => 14,
            Action::Redo => 15,
            Action::Transition { .. } => 16,
            Action::AddEffect { .. } => 17,
            Action::RemoveEffect { .. } => 18,
            Action::ClearEffects { .. } => 19,
            Action::DeleteRange { .. } => 20,
            Action::YankRange { .. } => 21,
            Action::PasteRange { .. } => 22,
            Action::AnnotationAdd { .. } => 23,
            Action::AnnotationAddAt { .. } => 26,
            Action::AnnotationRemove { .. } => 24,
            Action::AnnotationResolve { .. } => 25,
            Action::CropKey { .. } => 27,
        }
    }
}

/// How many slots the catalog has — the coverage tests assert exactly
/// this many are reachable from each spelling.
pub const SLOTS: usize = 28;

/// One representative action per [`Action::slot`], in slot order. Shared by
/// the core wire test and the protocol's wire walk, so a new variant cannot be
/// covered in one place and missed in the other. The CLI/`:cmd` parity tests
/// keep their own command lists because they test a different spelling.
#[doc(hidden)]
pub fn sample_actions() -> Vec<Action> {
    let gap = Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    });
    vec![
        Action::TrimIn {
            track: 0,
            at: 1.0,
            ripple: false,
        },
        Action::TrimOut {
            track: 0,
            at: 1.0,
            ripple: true,
        },
        Action::Split { track: 0, at: 1.5 },
        Action::InsertGap {
            track: 0,
            at: 2.0,
            len: GapLen::Frames(12),
        },
        Action::Delete {
            track: 0,
            target: Target::At(1.0),
            ripple: false,
        },
        Action::Yank {
            track: 0,
            target: Target::Clip(1),
        },
        Action::Paste {
            track: 0,
            at: 3.0,
            ripple: false,
            segment: Some(gap),
        },
        Action::SetSpeed {
            track: 0,
            clip: 1,
            rate: Seconds::new(30000, 1001),
        },
        Action::Extend {
            track: 0,
            target: Target::Segment(1),
            edge: Edge::Out,
            to: 4.0,
            ripple: false,
        },
        Action::PurgeStumps { track: None },
        Action::TrackAdd {
            kind: TrackKind::Video,
        },
        Action::TrackMute { track: 0 },
        Action::TrackRm { track: 1 },
        Action::AssetRm { id: 1 },
        Action::Undo,
        Action::Redo,
        Action::Transition {
            track: 0,
            at: 2.0,
            kind: TransitionKind::Dissolve,
            len: TransitionLen::Frames(12),
        },
        Action::AddEffect {
            track: 0,
            clip: 1,
            effect: Effect::Eq {
                brightness: 0.0,
                contrast: 1.0,
                saturation: 1.0,
            },
            index: None,
        },
        Action::RemoveEffect {
            track: 0,
            clip: 1,
            index: Some(0),
        },
        Action::ClearEffects { track: 0, clip: 1 },
        Action::DeleteRange {
            track: 0,
            start: 0,
            end: 1,
        },
        Action::YankRange {
            track: 0,
            start: 0,
            end: 1,
        },
        Action::PasteRange { track: 0, at: 3.0 },
        Action::AnnotationAdd {
            anchor: Anchor::Source {
                source: crate::annotation::SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(0),
            },
            kind: AnnotationKind::Note {
                text: "note".into(),
            },
        },
        Action::AnnotationRemove { id: 1 },
        Action::AnnotationResolve { id: 1 },
        Action::AnnotationAddAt {
            track: 0,
            at: 1.0,
            to: None,
            kind: AnnotationKind::Marker,
        },
        Action::CropKey {
            track: 0,
            clip: 1,
            at: 1.0,
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        },
    ]
}

/// The clip point at `at` on `track`. `end` prefers the clip whose tail
/// sits exactly on `at` (a cut belongs to the left clip); otherwise the
/// segment under `at` must be a clip.
fn annotation_point_at(
    project: &Project,
    track: usize,
    at: Seconds,
    end: bool,
) -> Result<ClipPoint, EditError> {
    let track_ref = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    if end {
        let mut cursor = Seconds::from_integer(0);
        for segment in &track_ref.segments {
            cursor += segment.duration();
            if cursor == at
                && let crate::timeline::Segment::Clip(clip) = segment
            {
                return Ok(ClipPoint {
                    clip: clip.id,
                    source: clip.asset_out,
                });
            }
        }
    }
    let index = track_ref.index_at(at).ok_or(EditError::NoSegment)?;
    match &track_ref.segments[index] {
        crate::timeline::Segment::Clip(clip) => Ok(ClipPoint {
            clip: clip.id,
            source: clip.source_at(at - track_ref.start_of(index)),
        }),
        crate::timeline::Segment::Gap(_) => Err(EditError::NoClip),
        crate::timeline::Segment::Transition(_) => Err(EditError::AnnotationBlend),
    }
}

/// What running an action produced. `changed` tells the caller whether
/// the project needs persisting (a yank only writes the register).
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// Human description of what happened, for the message line.
    pub desc: String,
    /// Whether the project changed (a yank only writes the register).
    pub changed: bool,
    /// Frame the playhead belongs on (undo/redo restore it); `None` keeps
    /// whatever anchoring the caller does.
    pub playhead: Option<i64>,
}

/// Whether `track` is the first video track — the timeline's master
/// sequence. Only inserts there ripple the other tracks; overlays and audio
/// beds stay where they were put.
fn is_base_video_track(project: &Project, track: usize) -> bool {
    project
        .timeline
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video)
        == Some(track)
}

/// The shift a base-track edit causes on every other track: the old timeline
/// position where the track's length changes and the signed delta. Comparing
/// exact segment snapshots absorbs transition-handle restoration: the net
/// delta is what followers move by.
fn track_shift(old: &Track, new: &Track) -> Result<Option<(Seconds, Seconds)>, EditError> {
    let mut prefix = 0;
    while prefix < old.segments.len()
        && prefix < new.segments.len()
        && old.segments[prefix] == new.segments[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.segments.len().saturating_sub(prefix)
        && suffix < new.segments.len().saturating_sub(prefix)
        && old.segments[old.segments.len() - 1 - suffix]
            == new.segments[new.segments.len() - 1 - suffix]
    {
        suffix += 1;
    }
    // The old track is validated, but the edit's intermediate `new` track may
    // hold a prefix sum that the exact rational can't represent (a one-frame
    // transition at an extreme fps). Refuse the whole edit with a typed
    // `TooLong` instead of panicking inside `Ratio`.
    let precise = || EditError::TooLong(MAX_TIMELINE_SECONDS);
    let old_end = old
        .checked_start_of(old.segments.len() - suffix)
        .ok_or_else(precise)?;
    let new_end = new
        .checked_start_of(new.segments.len() - suffix)
        .ok_or_else(precise)?;
    let delta = checked_sub(&new_end, &old_end).ok_or_else(precise)?;
    if delta == Seconds::from_integer(0) {
        Ok(None)
    } else {
        Ok(Some((old_end, delta)))
    }
}

/// Classify a sync-planning error. A missing clip id is fatal — the base edit
/// already committed to a split, so skipping it would land a half-synced
/// timeline. Any other unrepresentable boundary just leaves that track local.
fn sync_error(error: EditError, skip: impl FnOnce(&EditError) -> String) -> SyncError {
    if matches!(&error, EditError::Project(ProjectError::IdExhausted(..))) {
        SyncError::Fatal(error)
    } else {
        SyncError::Skip(skip(&error))
    }
}

/// Shift every other track by the base edit's delta. Growth inserts a gap;
/// shrink removes the span `[at + delta, at)`.
fn shift_other_tracks(
    project: &Project,
    except: usize,
    at: Seconds,
    delta: Seconds,
    next_id: &mut Option<u32>,
) -> Result<Vec<EditOp>, SyncError> {
    if delta > Seconds::from_integer(0) {
        return edit::ripple_other_tracks(project, except, secs_f64(&at), delta, next_id)
            .map_err(|e| sync_error(e, |e| e.to_string()));
    }
    let zero = Seconds::from_integer(0);
    let start = {
        let s = at + delta;
        if s < zero { zero } else { s }
    };
    let mut ops = Vec::new();
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        if ti == except || tr.segments.is_empty() || tr.end() <= start {
            continue;
        }
        let batch = edit::remove_span_on(project, ti, start, at, next_id).map_err(|e| {
            let label = track_label(project, ti);
            sync_error(e, |e| format!("{label}: {e}"))
        })?;
        ops.extend(batch.ops);
    }
    Ok(ops)
}

/// The first free clip id once `batch` has been applied, or `None` when the
/// id space is full. The base edit draws ids from the project counter when it
/// is planned, so the sync ripple must start above them — otherwise a split on
/// another track reuses an id the base edit just handed out, and a
/// clip-addressed action (`--clip`, `x`, extend) resolves to the wrong track.
///
/// `None` is not an error here: a sync that only shifts/removes (or inserts a
/// gap at a boundary) consumes no id. Only a sync split that actually takes one
/// later turns the full space into `IdExhausted`.
fn next_id_after(project: &Project, batch: &edit::Batch) -> Result<Option<u32>, EditError> {
    let mut after = project.clone();
    for op in &batch.ops {
        op.apply(&mut after)?;
    }
    Ok(after.next_clip_id().ok())
}

/// Why the base edit's sync ripple could not be planned. `Skip` is the
/// documented "that track stays local" case (a boundary a sync can't cut);
/// `Fatal` means the edit's own length is not representable exactly, so the
/// whole edit is refused with a typed error rather than landing half-applied.
enum SyncError {
    Skip(String),
    Fatal(EditError),
}

/// Compute the sync ops for a base-track batch. `growth_at` overrides the
/// shift point for an edit that grows (extend's armed edge, a gap insert);
/// shrink always removes at the end of the changed region.
fn sync_ops(
    project: &Project,
    track: usize,
    batch: &edit::Batch,
    growth_at: Option<f64>,
) -> Result<Vec<EditOp>, SyncError> {
    let old = project
        .timeline
        .track(track)
        .ok_or_else(|| SyncError::Skip(format!("track {} not found", track + 1)))?;
    let mut after = project.clone();
    for op in &batch.ops {
        op.apply(&mut after)
            .map_err(|e| SyncError::Skip(e.to_string()))?;
    }
    let new = after
        .timeline
        .track(track)
        .ok_or_else(|| SyncError::Skip(format!("track {} not found", track + 1)))?;
    let Some((at, delta)) = track_shift(old, new).map_err(SyncError::Fatal)? else {
        return Ok(Vec::new());
    };
    let at = if delta > Seconds::from_integer(0) {
        growth_at
            .map(|g| grid_time(project.fps.as_ref(), g))
            .unwrap_or(at)
    } else {
        at
    };
    let mut next = after.next_clip_id().ok();
    shift_other_tracks(project, track, at, delta, &mut next)
}

/// Apply a batch, extending it with the other-track shift when the target is
/// the base video track. A sync that cannot be expressed (a transition
/// boundary on another track) leaves that track local and says so; the base
/// edit still lands.
fn apply_synced(
    project: &mut Project,
    history: &mut History,
    track: usize,
    mut batch: edit::Batch,
    from: f64,
    growth_at: Option<f64>,
) -> Result<Outcome, EditError> {
    if is_base_video_track(project, track) {
        match sync_ops(project, track, &batch, growth_at) {
            Ok(ops) => batch.ops.extend(ops),
            Err(SyncError::Skip(reason)) => {
                batch.desc.push_str(&format!(" — sync skipped: {reason}"));
            }
            Err(SyncError::Fatal(e)) => return Err(e),
        }
    }
    run::apply(project, history, batch, from)
}


/// Park the playhead on the middle of blend `blend_id` after adding/retiming
/// it: the cut it covers is the overlap point, not either edge.
fn land_on_blend(project: &Project, track: usize, blend_id: u32, out: &mut Outcome) {
    if let Some(tr) = project.timeline.track(track)
        && let Some(i) = tr
            .segments
            .iter()
            .position(|s| matches!(s, Segment::Transition(t) if t.id == blend_id))
    {
        // The midpoint snaps to a frame; on a one-frame blend that lands a
        // frame *past* it (start + half a frame rounds up). Stay within the
        // blend: its last frame is the latest spot that still shows it.
        let fps = project.fps.as_ref();
        let start = secs_f64(&tr.start_of(i));
        let dur = secs_f64(&tr.segments[i].duration());
        let one_frame = fps.map_or(1.0, |f| 1.0 / secs_f64(f));
        let mid = (start + dur / 2.0).min(start + dur - one_frame);
        out.playhead = Some(frame_of(fps, mid));
    }
}

/// The track an action's target lives on. Position and segment-index
/// targets use the action's own track; a clip id resolves wherever the
/// clip is (ids are unique across tracks), so `--clip N` needs no
/// `--track`.
fn resolve_track(project: &Project, track: usize, target: Target) -> Result<usize, EditError> {
    match target {
        Target::Clip(id) => project
            .timeline
            .tracks
            .iter()
            .position(|t| t.clip_index(id).is_some())
            .ok_or(EditError::ClipNotFound(id)),
        _ => {
            if project.timeline.track(track).is_none() {
                return Err(EditError::TrackNotFound(track));
            }
            Ok(track)
        }
    }
}

/// The delete op for a target: under a position, a clip by id, or a
/// segment by index.
fn delete_batch(
    project: &Project,
    track: usize,
    target: Target,
    ripple: bool,
) -> Result<edit::Batch, EditError> {
    match target {
        Target::At(t) => {
            if ripple {
                edit::delete_ripple_on(project, track, t)
            } else {
                edit::delete_under_on(project, track, t)
            }
        }
        Target::Clip(id) => {
            if ripple {
                edit::delete_clip_ripple_by_id_on(project, track, id)
            } else {
                edit::delete_clip_by_id_on(project, track, id)
            }
        }
        Target::Segment(index) => edit::delete_segment_on(project, track, index, ripple),
    }
}

/// The segment a target addresses, for yank/extend resolution.
fn segment_at(project: &Project, track: usize, target: Target) -> Result<Segment, EditError> {
    let (index, _) = segment_index_at(project, track, target)?;
    Ok(project.timeline.tracks[track].segments[index].clone())
}

/// The segment index a target addresses (`Target::At` resolves through
/// the frame grid, like every other position).
fn segment_index_at(
    project: &Project,
    track: usize,
    target: Target,
) -> Result<(usize, &Segment), EditError> {
    let t = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let index = match target {
        Target::At(at) => t
            .index_at(grid_time(project.fps.as_ref(), at))
            .ok_or(EditError::NoSegment)?,
        Target::Clip(id) => t.clip_index(id).ok_or(EditError::ClipNotFound(id))?,
        Target::Segment(index) => {
            if index >= t.segments.len() {
                return Err(EditError::SegmentNotFound(index));
            }
            index
        }
    };
    Ok((index, &t.segments[index]))
}

/// Resolve a target + edge to the boundary an extend commits on. A gap
/// has no clip id: its head/tail are the two `Armed` gap forms.
fn arm(project: &Project, track: usize, target: Target, edge: Edge) -> Result<Armed, EditError> {
    let head = edge == Edge::In;
    if let Target::Clip(id) = target {
        return Ok(Armed::Clip { id, head });
    }
    let (index, seg) = segment_index_at(project, track, target)?;
    match seg {
        Segment::Clip(c) => Ok(Armed::Clip { id: c.id, head }),
        Segment::Gap(_) => Ok(if head {
            Armed::GapHead { index }
        } else {
            Armed::GapTail { index }
        }),
        // A transition isn't material to extend; phase 1 refuses it.
        Segment::Transition(_) => Err(EditError::Transition),
    }
}

/// Drop sub-frame stumps, clamp every clip to its media, and snap the
/// tracks onto the frame grid. Recorded as a whole-track-list change, so
/// undo restores exactly what the repair changed.
fn purge_stumps(
    project: &mut Project,
    history: &mut History,
    track: Option<usize>,
    from: f64,
) -> Result<Outcome, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let indices: Vec<usize> = match track {
        Some(n) => {
            if project.timeline.track(n).is_none() {
                return Err(EditError::TrackNotFound(n));
            }
            vec![n]
        }
        None => (0..project.timeline.tracks.len()).collect(),
    };
    let durations: std::collections::HashMap<u32, Seconds> = project
        .media
        .iter()
        .filter_map(|a| a.duration().map(|d| (a.id, d)))
        .collect();
    let playhead = frame_of(project.fps.as_ref(), from);
    // Repair each target track on a copy first: a clean project must not
    // record a `Change::Tracks` whose sides are identical. Compare the
    // repaired segments (not just the counts) so a bare grid snap, which no
    // counter reports, still records.
    let media = |id: u32| durations.get(&id).copied();
    let mut repairs: Vec<(usize, Vec<Segment>, usize, usize)> = Vec::new();
    for ti in &indices {
        let t = project
            .timeline
            .track(*ti)
            .ok_or(EditError::TrackNotFound(*ti))?;
        let mut clamped = t.clone();
        let adjusted = edit::clamp_to_media(&mut clamped, &media, fps).len();
        let (cleaned, dropped) = edit::purge_stumps(&clamped, fps);
        if cleaned != t.segments {
            repairs.push((*ti, cleaned, adjusted, dropped));
        }
    }
    if repairs.is_empty() {
        // Same backstop as `History::apply`'s empty batch: a no-op still
        // refuses a project that does not validate.
        project.validate()?;
        return Ok(Outcome {
            desc: "purged 0 sub-frame segment(s), adjusted 0 clip(s)".to_string(),
            changed: false,
            playhead: None,
        });
    }
    let (mut adjusted, mut dropped) = (0usize, 0usize);
    let desc = history.edit_tracks(project, playhead, |p| {
        for (ti, segments, a, d) in &repairs {
            p.timeline
                .track_mut(*ti)
                .ok_or(EditError::TrackNotFound(*ti))?
                .segments = segments.clone();
            adjusted += *a;
            dropped += *d;
        }
        Ok(format!(
            "purged {dropped} sub-frame segment(s), adjusted {adjusted} clip(s)"
        ))
    })?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Remove a track and its clips. The whole track list is recorded, so the
/// shifted indices are what undo restores — `nile undo` brings the track
/// (and its clips) back.
fn track_rm(
    project: &mut Project,
    history: &mut History,
    track: usize,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let desc = history.edit_tracks(project, playhead, |p| {
        let n = p.timeline.tracks.len();
        if track >= n {
            return Err(EditError::TrackNotFound(track));
        }
        let label = track_label(p, track);
        if p.timeline.tracks[track].kind == TrackKind::Video
            && p.timeline.video_tracks().count() <= 1
        {
            return Err(EditError::LastVideoTrack);
        }
        let removed = p.timeline.tracks.remove(track);
        let clips = removed
            .segments
            .iter()
            .filter(|s| matches!(s, Segment::Clip(_)))
            .count();
        Ok(if clips > 0 {
            format!("removed track {label} ({clips} clip(s) deleted)")
        } else {
            format!("removed track {label}")
        })
    })?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Short label for a track: `v1..` for video, `a1..` for audio, numbered
/// within their kind by stacking order (matches the TUI gutter).
pub fn track_label(project: &Project, ti: usize) -> String {
    let (mut v, mut a) = (0, 0);
    for (i, t) in project.timeline.tracks.iter().enumerate() {
        match t.kind {
            TrackKind::Video => v += 1,
            TrackKind::Audio => a += 1,
        }
        if i == ti {
            return match t.kind {
                TrackKind::Video => format!("v{v}"),
                TrackKind::Audio => format!("a{a}"),
            };
        }
    }
    "—".to_string()
}

/// The register description shown on a yank.
fn yank_desc(project: &Project, seg: &Segment) -> String {
    match seg {
        Segment::Clip(c) => format!("yanked clip #{}", c.id),
        Segment::Gap(g) => match project.fps {
            Some(f) => format!(
                "yanked gap (f{})",
                (secs_f64(&g.duration) * secs_f64(&f)).round() as i64
            ),
            None => "yanked gap".to_string(),
        },
        Segment::Transition(t) => format!("yanked transition #{}", t.id),
    }
}

// ------------------------------------------------------------ the register

mod parse;
mod register;
mod run;

pub use run::run_action;

pub use parse::{
    BOOL_FLAGS, EFFECT_USAGE, EffectArgs, ExpectArgs, Flags, ParseDefaults, ParseError,
    TRACK_USAGE, effect_from_args, expect_from_args, parse, split_args,
};
pub use register::{
    REGISTER_VERSION, Register, RegisterEntry, load_register, load_register_without_migration,
    register_path, save_register,
};

// ------------------------------------------------------------ parsing

#[cfg(test)]
mod tests;
