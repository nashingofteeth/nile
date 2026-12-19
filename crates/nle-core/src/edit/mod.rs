//! Editing as data: reversible segment operations + undo/redo history.
//!
//! Every edit is a small batch of segment ops (Insert / Remove / Replace
//! at a track index). Because a track is a SEQUENCE, the old special
//! cases are gone:
//!
//! - removing a segment is inherently a ripple (followers slide left);
//! - replacing a clip with a gap preserves the timeline end (dd);
//! - inserting a segment splits whatever is there and grows the end (P);
//! - the trailing gap is an ordinary segment — never special state.

use thiserror::Error;

use crate::project::{Project, ProjectError};
use crate::time::Seconds;
use crate::timeline::{Segment, TimelineError};

mod clamp;
mod clip;
mod effects;
mod extend;
mod history;
mod speed;
mod text;
mod transitions;
mod trim;
mod util;

pub(crate) use util::{raw_index_at, snap as snap_time};

pub use crate::provenance::{Actor, Provenance};
pub use clamp::{clamp_project, clamp_project_all, clamp_to_media, purge_stumps};
pub use clip::{
    delete_clip_by_id, delete_clip_by_id_on, delete_clip_ripple_by_id, delete_clip_ripple_by_id_on,
    delete_range_on, delete_ripple, delete_ripple_on, delete_segment, delete_segment_on,
    delete_under, delete_under_on, insert_gap, insert_gap_on, insert_segments_on,
    insert_segments_on_explicit, paste, paste_on, paste_on_explicit, paste_ripple, paste_ripple_on,
    paste_ripple_on_explicit, remove_span_on, remove_span_on_reserving, removed_range_span,
    ripple_other_tracks, split, split_all, split_on,
};
pub use effects::{
    add_effect, add_effect_on, clear_effects_on, remove_effect_on, replace_effect_on,
};
pub use extend::{
    absorb_outward, absorb_outward_on, extend_edge, extend_edge_on, extend_gap_end,
    extend_gap_end_on, extend_gap_head, extend_gap_head_on, extend_gap_tail, extend_gap_tail_on,
};
pub use history::{
    AnnotationsChange, AssetChange, Atom, AudioChange, Change, GroupChange, Histories,
    HistoriesState, History, HistoryEntry, HistoryEntryState, HistoryState, MediaGroupsChange,
    TrackChange, TracksChange, UndoOutcome,
};
pub use speed::{set_speed, set_speed_on};
pub use text::{add_text_on, set_text_on};
pub use transitions::{add_transition, retime_transition_on, transition_at};
pub use trim::{
    TrimPlan, is_gap_at, is_gap_at_on, ripple_gap_in, ripple_gap_in_on, ripple_gap_out,
    ripple_gap_out_on, trim_at_on, trim_at_on_plan, trim_in, trim_in_on, trim_in_on_plan,
    trim_in_ripple, trim_in_ripple_on, trim_in_ripple_on_plan, trim_out, trim_out_on,
    trim_out_on_plan, trim_out_ripple, trim_out_ripple_on, trim_out_ripple_on_plan,
    trim_segment_on, trim_segment_on_plan,
};

/// Deepest undo stack we keep (changes).
pub const MAX_HISTORY: usize = 100;
/// Sidecar file format version. No migration path is kept (see
/// README "Compatibility: none, by design"): old sidecars start fresh.
/// v7 stored clip speed as raw `speed_num`/`speed_den` integers; v8 stores
/// it as a `rational_ser` fraction like every other time in the Atom.
/// v9 persists the redo stack too, so `nile redo` works across processes.
/// v10 adds `Change::Tracks` (track add/mute/rm are undoable).
/// v13 follows the project's percentage `crop` (segments carry effects);
/// v14 follows the per-edge crop insets and percentage `scale`;
/// v15 follows the effects carried on a transition side; v16 carries each
/// change's `{ actor, at }` provenance; v17 keys the stacks by sequence;
/// v18 adds grouped changes (one undo step for a batch of actions);
/// v19 adds media-group creation/removal; v20 adds annotations; v21 scopes
/// timeline annotations into track changes; v22 stores crop as a window;
/// v23 adds crop keyframes; v24 adds sequence audio-post settings; v25 adds
/// the subject-box analysis check payload; v26 adds chapter titles to marker
/// annotations carried inside a change; v27 carries the crop origin that a
/// split/trim-in advances instead of rewriting keys; v28 carries optional
/// crop-keyframe easing; v29 carries sequence-level marker anchors; v30 drops
/// the unused `TrackChange.start_frame`; v31 adds `Atom::Text`; v32
/// generalizes effect keyframes (`Atom` carries keyed effects of every kind);
/// v33 carries the dip transition's color on `Atom::Transition`; v34 carries
/// `eq` temperature/tint/highlights/shadows.
pub const HISTORY_VERSION: u32 = 34;

/// Why an edit could not be applied.
#[derive(Debug, Error)]
pub enum EditError {
    /// No clip with that id on the addressed track.
    #[error("clip #{0} not found")]
    ClipNotFound(u32),
    /// The 0-based track index is out of range.
    #[error("no track #{0}")]
    TrackNotFound(usize),
    /// No segment at that 0-based index within the track.
    #[error("no segment at index {0}")]
    SegmentNotFound(usize),
    /// The addressed segment is a blend, which cannot be split/trimmed.
    #[error("a transition can't be split or trimmed — remove it (dd) instead")]
    Transition,
    /// The playhead lies inside a blend, where a paste is ambiguous.
    #[error("can't paste inside a transition — move the playhead to a clip or gap")]
    PasteTransition,
    /// A transition payload has no adjacent clip to attach to.
    #[error("a transition can't be pasted on its own — yank a clip instead")]
    PasteOrphanTransition,
    /// An overwrite would leave a blend without the neighbour its uncovered
    /// side reads, and refusal beats injecting black.
    #[error("the overwrite would cut transition #{0} — remove or trim it first")]
    OverwriteBlend(u32),
    /// A range boundary is a transition, so one side has no clip in the payload.
    #[error(
        "a pasted range can't start or end with a transition — include the clips on both sides"
    )]
    RangeTransition,
    /// `--percent` was given but no blend exists at the playhead.
    #[error("no transition at {0} — --percent only retimes an existing blend")]
    NoTransition(String),
    /// A fade's black side has no clip to trim through.
    #[error("a fade's black side has no clip to trim through")]
    NoClipSide,
    /// A full-clip fade replaced its whole clip, so no clip segment is left
    /// to give a trim or retime a handle back to.
    #[error(
        "this fade is the clip's whole span — there is no clip left to trim or retime; undo the fade or lift the span"
    )]
    TransitionOnlySpan,
    /// A trim would leave a blend without one of its handles.
    #[error("transition #{id} can't absorb the trim — {detail}")]
    BlendNoHandle {
        /// Id of the blend.
        id: u32,
        /// Why the blend cannot absorb the trim.
        detail: String,
    },
    /// A retime cannot leave both the clip and its nearest blend a frame.
    #[error(
        "clip #{clip} is too fast for transition #{id} — even a one-frame blend leaves no visible clip"
    )]
    SpeedBlend {
        /// Id of the retimed clip.
        clip: u32,
        /// Id of the blend that has no room.
        id: u32,
    },
    /// Effects are video-only.
    #[error("effects apply to video clips — that track is audio")]
    EffectsNeedVideo,
    /// The effect payload failed its own validation.
    #[error("effect is invalid: {0}")]
    InvalidEffect(&'static str),
    /// The clip carries no effects to address.
    #[error("clip #{0} has no effects")]
    NoEffects(u32),
    /// No effect at that 0-based position on the clip.
    #[error("clip #{0} has no effect #{1}")]
    EffectNotFound(u32, usize),
    /// The clip already carries one of that effect kind.
    #[error("clip #{0} already has a {1} effect — edit that row instead")]
    DuplicateEffect(u32, &'static str),
    /// Transitions are video-only.
    #[error("transitions apply to video tracks — that track is audio")]
    TransitionsNeedVideo,
    /// The operation needs the playhead inside a gap.
    #[error("playhead is not in a gap")]
    NoGap,
    /// The operation needs the playhead on a clip.
    #[error("no clip at that position — it is in a gap")]
    NoClip,
    /// A split position lands inside a blend, not a gap.
    #[error("no clip at that position — it is inside a transition")]
    SplitTransition,
    /// A note cannot anchor to a blend.
    #[error("a note can't anchor to a blend — move the playhead onto a clip")]
    AnnotationBlend,
    /// An annotation range is empty or reversed.
    #[error("an annotation range must end after it starts")]
    AnnotationRange,
    /// No segment at the addressed position.
    #[error("no segment at that position — the timeline is empty or the position is outside it")]
    NoSegment,
    /// The playhead is already on a segment edge, so there is nothing to trim.
    #[error("nothing to trim at {0} — the playhead is on a segment edge")]
    NothingToTrim(String),
    /// An explicit trim target does not contain the requested edge.
    #[error("the trim edge {at} is outside {target}")]
    TrimEdgeOutside {
        /// The requested edge, as a frame label.
        at: String,
        /// The addressed clip/segment.
        target: String,
    },
    /// A named trim would remove the whole segment, shifting `--seg` indices.
    #[error("a named trim can't consume {target} — use delete to remove it")]
    TrimWouldConsume {
        /// The addressed gap/transition.
        target: String,
    },
    /// The edit would leave a segment shorter than one frame.
    #[error("result would be shorter than one frame")]
    TooShort,
    /// The edit would exceed the given timeline length in seconds.
    #[error("that would make the timeline longer than {0} s")]
    TooLong(i64),
    /// A speed rate must be positive; the string is the offending value.
    #[error("speed must be positive (got {0})")]
    BadSpeed(String),
    /// An explicitly supplied segment is not a valid timeline segment.
    #[error("invalid segment: {0}")]
    InvalidSegment(String),
    /// The clip cannot extend past the end of its asset.
    #[error("cannot extend clip #{id} — no source after {out} (asset ends at {duration})")]
    BeyondAsset {
        /// Id of the clip.
        id: u32,
        /// The requested source out-point.
        out: String,
        /// The asset's duration.
        duration: String,
    },
    /// The clip cannot extend before the start of its asset.
    #[error("cannot extend clip #{id} — needs {needed} of source before its in-point ({ain})")]
    BeforeAsset {
        /// Id of the clip.
        id: u32,
        /// How much extra source the extension needs.
        needed: String,
        /// The clip's current source in-point.
        ain: String,
    },
    /// A batch of actions was empty.
    #[error("a batch needs at least one action")]
    EmptyBatch,
    /// The action was rejected by a remote session; the string explains.
    #[error("remote session: {0}")]
    Remote(String),
    /// Undo/redo cannot be nested inside a batch.
    #[error("undo/redo cannot be part of a batch")]
    BatchUndoRedo,
    /// The undo stack is empty.
    #[error("nothing to undo")]
    NothingToUndo,
    /// The redo stack is empty.
    #[error("nothing to redo")]
    NothingToRedo,
    /// The register holds nothing to paste.
    #[error("the yank register is empty — yank a segment first")]
    RegisterEmpty,
    /// The register's asset is not in this project's pool.
    #[error("the register was yanked from a different project — {0} is not in this pool")]
    RegisterForeign(String),
    /// The register holds a range; it needs a range paste.
    #[error("the register holds a range — paste it with visual p or :paste --range")]
    RangeRegister,
    /// Removing the sole video track is refused.
    #[error("can't remove the only video track")]
    LastVideoTrack,
    /// The extend operation refused for the given reason.
    #[error("{0}")]
    Extend(String),
    /// The persisted history no longer applies to the project.
    #[error("history entry does not apply: {0}")]
    History(String),
    /// The annotation belongs to another sequence.
    #[error("annotation #{0} belongs to sequence #{1} — switch to it first")]
    AnnotationSequence(u32, u32),
    /// The annotation has no editable text (an expectation).
    #[error("annotation #{0} has no editable text")]
    AnnotationNotText(u32),
    /// A crop keyframe was added before any crop effect exists.
    #[error("add a crop first — `effect crop --x …`")]
    NoCropEffect,
    /// An effect keyframe lies outside the clip.
    #[error("{0} key must be inside the clip")]
    EffectKeyOutside(&'static str),
    /// The crop's y inset leaves no room for the keyframe height.
    #[error("crop y leaves no room for a keyframe height")]
    CropKeyHeight,
    /// The effect has keys and the operation would discard them.
    #[error("{0} has keyframes — add a key with --at, or clear it first")]
    EffectKeysWouldBeLost(&'static str),
    /// A keyframed effect cannot sit beside a transition (transitions blend
    /// static material; keyed-blend support is a follow-up).
    #[error("an animated effect can't sit beside a transition (clip #{0})")]
    KeyedCropTransition(u32),
    /// The timeline has no frame rate yet (no clips imported).
    #[error("no frame rate set — add a clip first")]
    NoFps,
    /// A text segment cannot be split.
    #[error("a text segment can't be split — trim it instead")]
    TextSplit,
    /// Text segments have no playback speed.
    #[error("a text segment has no speed")]
    TextSpeed,
    /// Effects do not apply to text segments.
    #[error("a text segment takes no effects — edit its style instead")]
    TextEffects,
    /// Transitions need two clips; a text cannot be a blend side.
    #[error("transitions can't touch a text segment — blends need two clips")]
    TextTransition,
    /// Text segments cannot be extended (v1).
    #[error("a text segment can't be extended — trim it instead")]
    TextExtend,
    /// Text segments sit on video tracks only.
    #[error("text applies to video tracks — that track is audio")]
    TextNeedsVideo,
    /// The text/style payload failed validation.
    #[error("invalid text: {0}")]
    InvalidText(String),
    /// No text segment at that target.
    #[error("no text segment at that target")]
    NoText,
    /// The timeline model rejected the change.
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    /// The project model rejected the change.
    #[error(transparent)]
    Project(#[from] ProjectError),
}

/// One reversible change: a segment inserted / removed / replaced at an
/// index of a track's segment list.
///
/// NOTE: deliberately NOT serializable. The persisted history form is
/// `Change` (frame topologies); op shapes are runtime-only so refactors
/// here cannot break old sidecars.
#[derive(Debug, Clone, PartialEq)]
pub enum EditOp {
    /// Insert `segment` at `index`, splitting whatever sits there.
    Insert {
        /// 0-based track index.
        track: usize,
        /// 0-based position in the track's segment list.
        index: usize,
        /// The segment to insert.
        segment: Segment,
    },
    /// Remove the segment at `index`.
    ///
    /// The embedded segment is the removed snapshot (its inverse re-adds it).
    Remove {
        /// 0-based track index.
        track: usize,
        /// 0-based position in the track's segment list.
        index: usize,
        /// The removed segment, kept as the undo snapshot.
        segment: Segment,
    },
    /// Replace the segment at `index` with `after`.
    ///
    /// `before` is the safety snapshot: applying verifies it's still there.
    Replace {
        /// 0-based track index.
        track: usize,
        /// 0-based position in the track's segment list.
        index: usize,
        /// The expected current segment.
        before: Segment,
        /// The segment to install.
        after: Segment,
    },
}

impl EditOp {
    /// Apply to the project.
    pub fn apply(&self, project: &mut Project) -> Result<(), EditError> {
        let track = *match self {
            EditOp::Insert { track, .. }
            | EditOp::Remove { track, .. }
            | EditOp::Replace { track, .. } => track,
        };
        let segments = &mut project
            .timeline
            .tracks
            .get_mut(track)
            .ok_or(EditError::TrackNotFound(track))?
            .segments;
        match self {
            EditOp::Insert { index, segment, .. } => {
                if *index > segments.len() {
                    return Err(EditError::SegmentNotFound(*index));
                }
                segments.insert(*index, segment.clone());
            }
            EditOp::Remove { index, segment, .. } => {
                let current = segments
                    .get_mut(*index)
                    .ok_or(EditError::SegmentNotFound(*index))?;
                if current != segment {
                    return Err(EditError::Timeline(TimelineError::Corrupt(format!(
                        "segment {index} changed under the undo stack"
                    ))));
                }
                segments.remove(*index);
            }
            EditOp::Replace {
                index,
                before,
                after,
                ..
            } => {
                let current = segments
                    .get_mut(*index)
                    .ok_or(EditError::SegmentNotFound(*index))?;
                if current != before {
                    return Err(EditError::Timeline(TimelineError::Corrupt(format!(
                        "segment {index} changed under the undo stack"
                    ))));
                }
                *current = after.clone();
            }
        }
        Ok(())
    }

    /// The op that undoes this one.
    pub fn invert(&self) -> EditOp {
        match self {
            EditOp::Insert {
                track,
                index,
                segment,
            } => EditOp::Remove {
                track: *track,
                index: *index,
                segment: segment.clone(),
            },
            EditOp::Remove {
                track,
                index,
                segment,
            } => EditOp::Insert {
                track: *track,
                index: *index,
                segment: segment.clone(),
            },
            EditOp::Replace {
                track,
                index,
                before,
                after,
            } => EditOp::Replace {
                track: *track,
                index: *index,
                before: after.clone(),
                after: before.clone(),
            },
        }
    }
}

/// A user action: ops applied together, undone together.
/// Runtime-only (see `EditOp`): the persisted form is `Change`.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    /// The ops, applied in order and undone in reverse.
    pub ops: Vec<EditOp>,
    /// Human description, shown in the TUI message line.
    pub desc: String,
}

/// A half-open timeline interval `[start, end)` observed on the edited track.
/// Naming the two ends as fields keeps the order from getting lost when an
/// edit hands its span to the sync planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovedSpan {
    /// First removed timeline time.
    pub start: Seconds,
    /// First time after the removed span.
    pub end: Seconds,
}

impl RemovedSpan {
    /// Build a span from its two half-open ends (`start < end`).
    pub fn new(start: Seconds, end: Seconds) -> Self {
        Self { start, end }
    }
}

/// A length change a whole-sequence edit makes to the timeline. The two
/// variants keep the direction and endpoints from disagreeing; sync followers
/// and sequence-level markers consume the same value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineShift {
    /// Insert `delta` seconds at timeline position `at`.
    Insert {
        /// Position where the inserted time lands.
        at: Seconds,
        /// Positive inserted length.
        delta: Seconds,
    },
    /// Remove the half-open span `[start, end)`.
    Remove {
        /// First removed timeline time.
        start: Seconds,
        /// First time after the removed span.
        end: Seconds,
    },
}

#[cfg(test)]
mod tests;
