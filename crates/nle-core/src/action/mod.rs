//! The action catalog: one enum per user action, one executor, three
//! front-ends.
//!
//! Keybinds (TUI), `:cmd` lines (TUI), and CLI subcommands all build the
//! same [`Action`] values and run them through [`run_action`]. Adding a
//! variant is a compile error in every front-end that forgets it — the
//! parity guarantee is the exhaustive `match`, not a checklist.
//!
//! Purity line: `Action` covers everything that mutates a
//! [`Project`](crate::project::Project) or its undo
//! [`History`](crate::edit::History) from model state alone. Commands that need
//! processes (probe, export, detect, EDL/OTIO import) stay in the CLI crate
//! and speak to this module only through the values they construct.

use serde::{Deserialize, Serialize};

use crate::annotation::{Anchor, AnnotationKind};
use crate::time::Seconds;
use crate::timeline::{Ease, Effect, Gap, Segment, TrackKind, TransitionKind};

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
        /// Ease shaping the move ending at this key (default: linear).
        #[serde(default, skip_serializing_if = "Ease::is_linear")]
        ease: Ease,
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

/// One slot per [`Action`] variant, plus the `Count` sentinel. `#[repr(usize)]`
/// makes `SLOTS` derive from the enum's length, and the exhaustive
/// `From<&Action>` below makes a new variant a compile error until it names a
/// slot — a variant cannot reuse another's number and still compile.
#[repr(usize)]
enum Slot {
    TrimIn = 0,
    TrimOut = 1,
    Split = 2,
    InsertGap = 3,
    Delete = 4,
    Yank = 5,
    Paste = 6,
    SetSpeed = 7,
    Extend = 8,
    PurgeStumps = 9,
    TrackAdd = 10,
    TrackMute = 11,
    TrackRm = 12,
    AssetRm = 13,
    Undo = 14,
    Redo = 15,
    Transition = 16,
    AddEffect = 17,
    RemoveEffect = 18,
    ClearEffects = 19,
    DeleteRange = 20,
    YankRange = 21,
    PasteRange = 22,
    AnnotationAdd = 23,
    AnnotationRemove = 24,
    AnnotationResolve = 25,
    AnnotationAddAt = 26,
    CropKey = 27,
    /// Sentinel: the number of real slots. Never an action's slot.
    #[doc(hidden)]
    Count = 28,
}

impl From<&Action> for Slot {
    fn from(action: &Action) -> Self {
        match action {
            Action::TrimIn { .. } => Slot::TrimIn,
            Action::TrimOut { .. } => Slot::TrimOut,
            Action::Split { .. } => Slot::Split,
            Action::InsertGap { .. } => Slot::InsertGap,
            Action::Delete { .. } => Slot::Delete,
            Action::Yank { .. } => Slot::Yank,
            Action::Paste { .. } => Slot::Paste,
            Action::SetSpeed { .. } => Slot::SetSpeed,
            Action::Extend { .. } => Slot::Extend,
            Action::PurgeStumps { .. } => Slot::PurgeStumps,
            Action::TrackAdd { .. } => Slot::TrackAdd,
            Action::TrackMute { .. } => Slot::TrackMute,
            Action::TrackRm { .. } => Slot::TrackRm,
            Action::AssetRm { .. } => Slot::AssetRm,
            Action::Undo => Slot::Undo,
            Action::Redo => Slot::Redo,
            Action::Transition { .. } => Slot::Transition,
            Action::AddEffect { .. } => Slot::AddEffect,
            Action::RemoveEffect { .. } => Slot::RemoveEffect,
            Action::ClearEffects { .. } => Slot::ClearEffects,
            Action::DeleteRange { .. } => Slot::DeleteRange,
            Action::YankRange { .. } => Slot::YankRange,
            Action::PasteRange { .. } => Slot::PasteRange,
            Action::AnnotationAdd { .. } => Slot::AnnotationAdd,
            Action::AnnotationRemove { .. } => Slot::AnnotationRemove,
            Action::AnnotationResolve { .. } => Slot::AnnotationResolve,
            Action::AnnotationAddAt { .. } => Slot::AnnotationAddAt,
            Action::CropKey { .. } => Slot::CropKey,
        }
    }
}

impl Action {
    /// The catalog's slot number, in `0..SLOTS`. The exhaustive
    /// `From<&Action> for Slot` is the compile-time tie: a new variant fails
    /// to build until it names its own slot, and [`SLOTS`] comes from the
    /// `Slot::Count` sentinel rather than a hand-set number. That is what lets
    /// the parity tests prove that *both* other spellings (the `:cmd` grammar
    /// and the CLI) cover the whole catalog.
    pub fn slot(&self) -> usize {
        Slot::from(self) as usize
    }
}

/// How many slots the catalog has — the coverage tests assert exactly
/// this many are reachable from each spelling. Derived from `Slot::Count`.
pub const SLOTS: usize = Slot::Count as usize;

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
            kind: AnnotationKind::Marker { text: None },
        },
        Action::CropKey {
            track: 0,
            clip: 1,
            at: 1.0,
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            ease: Ease::Smoothstep,
        },
    ]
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

// ------------------------------------------------------------ the register

mod parse;
mod register;
mod run;

#[cfg(test)]
pub(crate) use run::track_shift;
pub use run::{run_action, track_label};

pub use parse::{
    AnnotationAddArgs, BOOL_FLAGS, EFFECT_USAGE, EffectArgs, ExpectArgs, Flags,
    OPTIONAL_BOOL_FLAGS, ParseDefaults, ParseError, SHORT_FLAGS, TRACK_USAGE, annotation_add,
    effect_from_args, expect_from_args, parse, parse_ease, split_args,
};
pub use register::{
    REGISTER_VERSION, Register, RegisterEntry, load_register, load_register_without_migration,
    register_path, save_register,
};

// ------------------------------------------------------------ parsing

#[cfg(test)]
mod tests;
