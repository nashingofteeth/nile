//! The persisted shape of the undo stack: segment snapshots, the `Change`
//! enum, and the conversion between an `Atom` and a live `Segment`.
//!
//! This module owns only data: applying a change lives in `apply`, and the
//! stacks themselves in the parent. Keeping the wire/sidecar types apart is
//! what lets the sidecar version move without touching undo/redo logic.

use serde::{Deserialize, Serialize};

use crate::annotation::{Anchor, Annotation};
use crate::group::MediaGroup;
use crate::project::{Asset, AudioSettings, LinkId, Project};
use crate::provenance::Provenance;
use crate::time::Seconds;
use crate::timeline::{
    AdjustmentSegment, Clip, Effect, Gap, NestedSequence, Segment, TextSegment, TextStyle, Track,
    Transition, TransitionKind, TransitionSource,
};

use super::super::EditError;

/// One timeline segment, snapshotted for the undo stack. Clips are located
/// by segment id (robust to index shifts) and carry their **exact** source
/// times and speed, so undo/redo restores the clip bit-for-bit. (The old
/// frame-count form quantized source seconds to the project fps, which
/// perturbed speed-changed clips on every undo until sub-frame slivers
/// appeared and a zero-frame span failed validation.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Atom {
    /// A clip, located by its segment id.
    Clip {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Id of the pooled asset.
        asset: u32,
        /// Source in-point in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        asset_in: Seconds,
        /// Source out-point in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        asset_out: Seconds,
        /// Playback speed as a reduced fraction; `1/1` is normal. Rational
        /// (via `rational_ser`, like every other time here) so undo/redo is
        /// exact — and so a corrupt sidecar is rejected at parse time
        /// instead of panicking inside `Ratio::new` on a zero denominator.
        #[serde(with = "crate::time::rational_ser")]
        speed: Seconds,
        /// Per-clip effects, so undo/redo restores them bit-for-bit.
        effects: Vec<Effect>,
        /// Optional explicit link group id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<LinkId>,
    },
    /// Empty space of `duration`.
    Gap {
        /// Length of the gap in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        duration: Seconds,
    },
    /// A text segment, restored bit-for-bit (text, duration and style).
    Text {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Length of the text in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        duration: Seconds,
        /// The rendered text.
        text: String,
        /// The typed style.
        style: TextStyle,
    },
    /// An adjustment layer, restored bit-for-bit (duration and effects).
    Adjustment {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Length of the adjustment span in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        duration: Seconds,
        /// The effect stack applied to the lower composite.
        effects: Vec<Effect>,
    },
    /// A nested-sequence window, restored bit-for-bit.
    Sequence {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Id of the referenced sequence.
        sequence: u32,
        /// Start of the played window in the referenced timeline.
        #[serde(with = "crate::time::rational_ser")]
        sequence_in: Seconds,
        /// End of the played window in the referenced timeline.
        #[serde(with = "crate::time::rational_ser")]
        sequence_out: Seconds,
    },
    /// A transition, with both of its source sides (as stored on the model
    /// segment), so undo/redo restores it bit-for-bit.
    Transition {
        /// Segment id, stable across index shifts.
        id: u32,
        /// Blend length in exact seconds.
        #[serde(with = "crate::time::rational_ser")]
        dur: Seconds,
        /// Visual blend kind.
        kind: TransitionKind,
        /// The outgoing side, rendering the left neighbour.
        a: TransitionSource,
        /// The incoming side, rendering the right neighbour.
        b: TransitionSource,
    },
}

/// One undoable user action. A timeline edit carries the affected track's
/// exact before/after segment snapshots; a pool edit carries the media list
/// before/after. The enum keeps undo/redo exhaustive:
/// a new change kind is a compile error until it is handled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// One track's segment topology changed.
    Track(TrackChange),
    /// The track set changed (add/mute/remove).
    Tracks(TracksChange),
    /// The media pool changed.
    Assets(AssetChange),
    /// A batch of changes undone as one step.
    Group(GroupChange),
    /// The media-group list changed.
    MediaGroups(MediaGroupsChange),
    /// A sequence's annotations changed.
    Annotations(AnnotationsChange),
    /// A sequence's audio-post settings changed.
    Audio(AudioChange),
}

impl Change {
    /// Human description of the change.
    pub fn desc(&self) -> &str {
        match self {
            Change::Track(c) => &c.desc,
            Change::Tracks(c) => &c.desc,
            Change::Assets(c) => &c.desc,
            Change::Group(c) => &c.desc,
            Change::MediaGroups(c) => &c.desc,
            Change::Annotations(c) => &c.desc,
            Change::Audio(c) => &c.desc,
        }
    }

    /// Playhead frame recorded with the change.
    pub fn playhead(&self) -> i64 {
        match self {
            Change::Track(c) => c.playhead,
            Change::Tracks(c) => c.playhead,
            Change::Assets(c) => c.playhead,
            Change::Group(c) => c.playhead,
            Change::MediaGroups(c) => c.playhead,
            Change::Annotations(c) => c.playhead,
            Change::Audio(c) => c.playhead,
        }
    }

    /// Provenance recorded with the change.
    pub fn provenance(&self) -> &Provenance {
        match self {
            Change::Track(c) => &c.provenance,
            Change::Tracks(c) => &c.provenance,
            Change::Assets(c) => &c.provenance,
            Change::Group(c) => &c.provenance,
            Change::MediaGroups(c) => &c.provenance,
            Change::Annotations(c) => &c.provenance,
            Change::Audio(c) => &c.provenance,
        }
    }

    /// The sequence this change edits, or `None` for project-wide state.
    ///
    /// `Group` is `None` because `group_newest` wraps changes that were
    /// already pushed — and counted — one by one; it never re-pushes the
    /// group through this path.
    pub(super) fn sequence(&self) -> Option<u32> {
        match self {
            Change::Track(c) => Some(c.sequence),
            Change::Tracks(c) => Some(c.sequence),
            Change::Annotations(c) => Some(c.sequence),
            Change::Audio(c) => Some(c.sequence),
            Change::Assets(_) | Change::MediaGroups(_) | Change::Group(_) => None,
        }
    }
}

/// A timeline edit: the affected track's exact segment snapshots before and
/// after (source times, speed and effects included). Undo substitutes
/// `before` for `after`; redo does the reverse. `playhead` is the timeline
/// frame the edit was made from, restored on undo/redo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackChange {
    /// Sequence the track belongs to.
    pub sequence: u32,
    /// 0-based index of the track.
    pub track: usize,
    /// The track's segments before the edit.
    pub before: Vec<Atom>,
    /// The track's segments after the edit.
    pub after: Vec<Atom>,
    /// Timeline annotations before/after the edit, scoped to `sequence`.
    pub annotations_before: Vec<Annotation>,
    /// Timeline annotations after the edit.
    pub annotations_after: Vec<Annotation>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A whole-track-list edit — adding, muting, or removing a track. Segment
/// edits carry a `TrackChange` (one track's topology); this is for the
/// operations that change the track *set*, which segment snapshots can't
/// express.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TracksChange {
    /// Sequence whose track list changed.
    pub sequence: u32,
    /// The track list before the edit.
    pub before: Vec<Track>,
    /// The track list after the edit.
    pub after: Vec<Track>,
    /// Timeline annotations before/after the edit, scoped to `sequence`.
    pub annotations_before: Vec<Annotation>,
    /// Timeline annotations after the edit.
    pub annotations_after: Vec<Annotation>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A media-pool edit: the whole pool before and after (probes included).
/// Undo verifies the pool matches the recorded side, so an out-of-band change
/// refuses loudly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetChange {
    /// The pool before the edit.
    pub before: Vec<Asset>,
    /// The pool after the edit.
    pub after: Vec<Asset>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// Several changes applied by one call, so one undo step restores the whole
/// batch. Undo runs the children in reverse, redo in order; each child still
/// verifies its own recorded side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupChange {
    /// The grouped changes, applied in order.
    pub changes: Vec<Change>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A media-group list edit: creating or removing a logical recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaGroupsChange {
    /// The media-group list before the edit.
    pub before: Vec<MediaGroup>,
    /// The media-group list after the edit.
    pub after: Vec<MediaGroup>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// An annotation-list edit: adding, removing or resolving an annotation.
/// `before`/`after` hold only `sequence`'s annotations — history stacks are
/// per sequence, so a project-wide snapshot would invalidate another stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationsChange {
    /// Sequence whose annotations changed.
    pub sequence: u32,
    /// The sequence's annotations before the edit.
    pub before: Vec<Annotation>,
    /// The sequence's annotations after the edit.
    pub after: Vec<Annotation>,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

/// A sequence-level settings edit (audio post). Exact equality is the
/// verification, like the track list: a settings change outside the undo
/// stack refuses loudly rather than overwriting it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioChange {
    /// Sequence whose audio settings changed.
    pub sequence: u32,
    /// Settings before the edit.
    pub before: AudioSettings,
    /// Settings after the edit.
    pub after: AudioSettings,
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}

pub(super) fn scoped_annotations(project: &Project, sequence: u32) -> Vec<Annotation> {
    project.annotations_for(sequence).cloned().collect()
}

pub(super) fn has_timeline_anchors(annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| matches!(annotation.anchor, Anchor::Timeline { .. }))
}

/// Refuse to record an annotation edit on a stack it does not belong to.
pub(super) fn check_annotation_sequence(
    project: &Project,
    sequence: u32,
    id: u32,
) -> Result<(), EditError> {
    match project.annotation(id) {
        Some(annotation) if annotation.sequence != sequence => {
            Err(EditError::AnnotationSequence(id, annotation.sequence))
        }
        _ => Ok(()),
    }
}
/// What an undo/redo restored: the description and the playhead frame.
#[derive(Debug, Clone, PartialEq)]
pub struct UndoOutcome {
    /// Human description of the change.
    pub desc: String,
    /// Timeline frame the edit was made from; restored on undo/redo.
    pub playhead: i64,
    /// Who recorded the change and when.
    pub provenance: Provenance,
}
pub(super) fn atom_from_segment(seg: &Segment) -> Atom {
    match seg {
        Segment::Clip(c) => Atom::Clip {
            id: c.id,
            asset: c.asset,
            asset_in: c.asset_in,
            asset_out: c.asset_out,
            speed: c.speed,
            effects: c.effects.clone(),
            link: c.link,
        },
        Segment::Gap(g) => Atom::Gap {
            duration: g.duration,
        },
        Segment::Transition(t) => Atom::Transition {
            id: t.id,
            dur: t.dur,
            kind: t.kind,
            a: t.a.clone(),
            b: t.b.clone(),
        },
        Segment::Text(t) => Atom::Text {
            id: t.id,
            duration: t.duration,
            text: t.text.clone(),
            style: t.style.clone(),
        },
        Segment::Adjustment(a) => Atom::Adjustment {
            id: a.id,
            duration: a.duration,
            effects: a.effects.clone(),
        },
        Segment::Sequence(n) => Atom::Sequence {
            id: n.id,
            sequence: n.sequence,
            sequence_in: n.sequence_in,
            sequence_out: n.sequence_out,
        },
    }
}

pub(super) fn segment_from_atom(atom: &Atom) -> Segment {
    match atom {
        Atom::Clip {
            id,
            asset,
            asset_in,
            asset_out,
            speed,
            effects,
            link,
        } => Segment::Clip(Clip {
            id: *id,
            asset: *asset,
            asset_in: *asset_in,
            asset_out: *asset_out,
            speed: *speed,
            effects: effects.clone(),
            link: *link,
        }),
        Atom::Gap { duration } => Segment::Gap(Gap {
            duration: *duration,
        }),
        Atom::Transition {
            id,
            dur,
            kind,
            a,
            b,
        } => Segment::Transition(Transition {
            id: *id,
            dur: *dur,
            kind: *kind,
            a: a.clone(),
            b: b.clone(),
        }),
        Atom::Text {
            id,
            duration,
            text,
            style,
        } => Segment::Text(TextSegment {
            id: *id,
            duration: *duration,
            text: text.clone(),
            style: style.clone(),
        }),
        Atom::Adjustment {
            id,
            duration,
            effects,
        } => Segment::Adjustment(AdjustmentSegment {
            id: *id,
            duration: *duration,
            effects: effects.clone(),
        }),
        Atom::Sequence {
            id,
            sequence,
            sequence_in,
            sequence_out,
        } => Segment::Sequence(NestedSequence {
            id: *id,
            sequence: *sequence,
            sequence_in: *sequence_in,
            sequence_out: *sequence_out,
        }),
    }
}

pub(super) fn snapshot_track(track: &Track) -> Vec<Atom> {
    track.segments.iter().map(atom_from_segment).collect()
}
