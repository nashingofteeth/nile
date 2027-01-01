//! The action catalog: one enum per user action, one executor, four
//! front-ends.
//!
//! Keybinds (TUI), `:cmd` lines (TUI), CLI subcommands and the serve/MCP
//! action method all build the same [`Action`] values and run them through
//! [`run_action`]. The executor and the audit matches (`reaction_for`,
//! `reanchors`) are exhaustive, so a new variant is a compile error there;
//! keybinds are not one match over `Action` (some actions have no key of
//! their own), and CLI/`:cmd`/serve parsing is a slot-guarded list, so a new
//! action needs one `action_table!` row and its parser entry, pinned by the
//! parity tests.
//!
//! Purity line: `Action` covers everything that mutates a
//! [`Project`](crate::project::Project) or its undo
//! [`History`](crate::edit::History) from model state alone. Commands that need
//! processes (probe, export, detect, EDL/OTIO import) stay in the CLI crate
//! and speak to this module only through the values they construct.

use serde::{Deserialize, Serialize};

use crate::annotation::{Anchor, AnnotationKind};
use crate::time::Seconds;
use crate::timeline::{
    Clip, Ease, Effect, Gap, ImageMatteChannel, ResolvedEffect, Segment, TextStyle, TrackKind,
    TransitionKind,
};

/// Default crossfade length, in project frames.
pub const DEFAULT_TRANSITION_FRAMES: i64 = 12;

/// A range delete ripples (Extract) unless the caller asks for a Lift.
fn default_ripple() -> bool {
    true
}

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

/// A stable addressee for a trim (`--clip N` / `--seg N`). `--at` still names
/// the new edge and must lie inside this target; there is deliberately no
/// `At` variant — the edge is already the position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrimTarget {
    /// A clip by id (finds its own track, like every `--clip`).
    Clip(u32),
    /// A segment by 0-based index in the action's track.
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

/// How long a text segment is. `Seconds` resolves against the project's
/// frame rate at run time, like `GapLen`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextLen {
    /// A whole number of project frames.
    Frames(i64),
    /// An absolute length in seconds, snapped to the frame grid at run time.
    Seconds(f64),
}

/// How long an adjustment layer is. `Seconds` resolves against the project's
/// frame rate at run time, like `TextLen`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentLen {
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

fn default_eq_temperature() -> f64 {
    crate::timeline::EQ_TEMPERATURE_NEUTRAL
}

/// One keyframe's typed parameter snapshot. The variant is the effect kind,
/// so an [`Action::EffectKey`] always names the effect row it edits; the
/// closed enum keeps every per-kind key operation exhaustive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EffectKeyParams {
    /// A crop window, as percentages of the picture at this point in the
    /// chain.
    Crop {
        /// Window x, as a percentage of the source width.
        x: f64,
        /// Window y, as a percentage of the source height.
        y: f64,
        /// Window width, as a percentage of the source width.
        w: f64,
        /// Window height, as a percentage of the source height.
        h: f64,
    },
    /// Scale percentages (100 = unchanged).
    Scale {
        /// Width, as a percentage of the current picture width.
        w: f64,
        /// Height, as a percentage of the current picture height.
        h: f64,
    },
    /// Offset travel percentages (±100 = fully off-screen).
    Offset {
        /// Horizontal move, as a percentage of the distance to the edge.
        x: f64,
        /// Vertical move, as a percentage of the distance to the edge.
        y: f64,
    },
    /// Soft elliptical matte window and feather percentages.
    Matte {
        /// Ellipse window x, as a percentage of the picture width.
        x: f64,
        /// Ellipse window y, as a percentage of the picture height.
        y: f64,
        /// Ellipse window width, as a percentage of the picture width.
        w: f64,
        /// Ellipse window height, as a percentage of the picture height.
        h: f64,
        /// Soft edge width, as a percentage of the ellipse radius.
        feather: f64,
    },
    /// `eq` values: ffmpeg units plus colour controls (neutral 0/1/1, 6500 K, 0).
    Eq {
        /// Brightness fraction, −1..1.
        brightness: f64,
        /// Contrast fraction.
        contrast: f64,
        /// Saturation fraction.
        saturation: f64,
        /// White balance in Kelvin, 1000..=40000, neutral 6500.
        #[serde(default = "default_eq_temperature")]
        temperature: f64,
        /// Green↔magenta balance, −1..=1 (positive = magenta), neutral 0.
        #[serde(default)]
        tint: f64,
        /// Highlight tonal recovery/boost, −1..=1, neutral 0.
        #[serde(default)]
        highlights: f64,
        /// Shadow tonal lift/crush, −1..=1, neutral 0.
        #[serde(default)]
        shadows: f64,
    },
    /// A discrete image/bitmap matte path, channel and polarity.
    ImageMatte {
        /// Path to the mask image file.
        path: String,
        /// Mask image plane (`luma` default, or `alpha`).
        #[serde(default)]
        channel: ImageMatteChannel,
        /// Invert the mask polarity.
        #[serde(default)]
        invert: bool,
    },
    /// A discrete 3D LUT path.
    Lut {
        /// Path to the 3D LUT file.
        path: String,
    },
}

impl EffectKeyParams {
    /// The short effect kind name (`crop`, `scale`, `offset`, `matte`, `eq`, `lut`).
    pub fn kind(&self) -> &'static str {
        match self {
            EffectKeyParams::Crop { .. } => "crop",
            EffectKeyParams::Scale { .. } => "scale",
            EffectKeyParams::Offset { .. } => "offset",
            EffectKeyParams::Matte { .. } => "matte",
            EffectKeyParams::ImageMatte { .. } => "image-matte",
            EffectKeyParams::Eq { .. } => "eq",
            EffectKeyParams::Lut { .. } => "lut",
        }
    }

    /// Snapshot an effect's base parameters as key params (the key kind
    /// matches the effect kind).
    pub fn from_effect(effect: &Effect) -> Self {
        match effect {
            Effect::Crop { x, y, w, h, .. } => EffectKeyParams::Crop {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
            },
            Effect::Scale { w, h, .. } => EffectKeyParams::Scale { w: *w, h: *h },
            Effect::Offset { x, y, .. } => EffectKeyParams::Offset { x: *x, y: *y },
            Effect::Matte {
                x,
                y,
                w,
                h,
                feather,
                ..
            } => EffectKeyParams::Matte {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                feather: *feather,
            },
            Effect::ImageMatte {
                path,
                channel,
                invert,
                ..
            } => EffectKeyParams::ImageMatte {
                path: path.clone(),
                channel: *channel,
                invert: *invert,
            },
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                ..
            } => EffectKeyParams::Eq {
                brightness: *brightness,
                contrast: *contrast,
                saturation: *saturation,
                temperature: *temperature,
                tint: *tint,
                highlights: *highlights,
                shadows: *shadows,
            },
            Effect::Lut { path, .. } => EffectKeyParams::Lut { path: path.clone() },
        }
    }

    /// Snapshot a resolved effect at a sample time as key params.
    pub fn from_resolved(resolved: &ResolvedEffect) -> Self {
        match resolved {
            ResolvedEffect::Crop(w) => EffectKeyParams::Crop {
                x: w.x,
                y: w.y,
                w: w.w,
                h: w.h,
            },
            ResolvedEffect::Scale(s) => EffectKeyParams::Scale { w: s.w, h: s.h },
            ResolvedEffect::Offset(o) => EffectKeyParams::Offset { x: o.x, y: o.y },
            ResolvedEffect::Matte(m) => EffectKeyParams::Matte {
                x: m.x,
                y: m.y,
                w: m.w,
                h: m.h,
                feather: m.feather,
            },
            ResolvedEffect::ImageMatte(m) => EffectKeyParams::ImageMatte {
                path: m.path.clone(),
                channel: m.channel,
                invert: m.invert,
            },
            ResolvedEffect::Eq(e) => EffectKeyParams::Eq {
                brightness: e.brightness,
                contrast: e.contrast,
                saturation: e.saturation,
                temperature: e.temperature,
                tint: e.tint,
                highlights: e.highlights,
                shadows: e.shadows,
            },
            ResolvedEffect::Lut(l) => EffectKeyParams::Lut {
                path: l.path.clone(),
            },
        }
    }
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
        /// Trim this segment only; absent = the segment under `at`. Additive
        /// wire field: old requests omit it and keep the positional rule.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<TrimTarget>,
    },
    /// Move the out-edge (`o` / `O`).
    TrimOut {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the edge, in seconds.
        at: f64,
        /// Slide the followers instead of leaving a gap.
        ripple: bool,
        /// Trim this segment only; absent = the segment under `at`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<TrimTarget>,
    },
    /// Cut at `at` (`s`).
    Split {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the cut, in seconds.
        at: f64,
    },
    /// Cut every track's clip at `at` in one undo step (`C`,
    /// `:split-all`, `nile split-all`).
    SplitAll {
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
        /// Ripple (Extract) instead of leaving a same-length gap (Lift).
        /// Defaults to true so older wire requests keep their Extract
        /// behaviour.
        #[serde(default = "default_ripple")]
        ripple: bool,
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
    /// Add a point marker at an absolute sequence time (`:marker`, and a
    /// point `annotation add --marker`). Unlike [`Action::AnnotationAddAt`]
    /// this is not tied to a clip: it can sit on a gap and survives the clip
    /// being deleted.
    AnnotationAddSequence {
        /// Timeline position, in seconds.
        at: f64,
        /// Marker, with its optional title.
        kind: AnnotationKind,
    },
    /// Retarget an annotation's anchor (for example after a split or
    /// replace-range moved its clip/source). Validated before saving and
    /// undoable like any annotation edit.
    AnnotationRetarget {
        /// Annotation id.
        id: u32,
        /// Replacement anchor (`Source`, `Sequence` or `Timeline`).
        anchor: Anchor,
    },
    /// Replace a timeline interval with explicit segments (clips, gaps,
    /// text, transitions, effects) in one undo step; track sync/clamping and
    /// surviving split IDs follow the normal engine edits.
    ReplaceRange {
        /// 0-based track index.
        track: usize,
        /// Timeline start, in seconds.
        start: f64,
        /// Timeline end, in seconds.
        end: f64,
        /// Segments inserted in place of the range.
        segments: Vec<Segment>,
    },
    /// Replace a note or marker's text (`:annotation retitle`). A blank
    /// marker title makes a bare marker; a note refuses blank text.
    AnnotationRetitle {
        /// Annotation id.
        id: u32,
        /// New text.
        text: String,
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
    /// Add or replace a keyframe on the clip's effect of `params.kind()` at
    /// a timeline position.
    EffectKey {
        /// 0-based track index.
        track: usize,
        /// Id of the clip to key.
        clip: u32,
        /// Timeline position of the key, in seconds.
        at: f64,
        /// The typed parameter snapshot for the key's effect kind.
        params: EffectKeyParams,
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
    /// Retime a clip; the track ripples to fit (`r`, `:speed`). `rate` is the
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
    /// Add a transition at a boundary (`x`, `:transition`), or edit an
    /// existing blend's kind and/or length. Omitted `kind` keeps an existing
    /// blend's kind and defaults a new blend to dissolve; omitted `len` keeps
    /// an existing blend's duration and defaults a new blend to 12 frames.
    Transition {
        /// 0-based track index.
        track: usize,
        /// Timeline position of the boundary, in seconds.
        at: f64,
        /// Visual blend kind; `None` keeps/defaults.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<TransitionKind>,
        /// How long the blend is, a retime rate, or `None` to keep/default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        len: Option<TransitionLen>,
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
    /// Enable or disable a track's base-ripple sync (`:track sync N on|off`).
    /// The first video track is the master and refuses `off`.
    TrackSync {
        /// 0-based track index.
        track: usize,
        /// Whether a base-track length change ripples this track.
        sync: bool,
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
    /// Add a rendered text segment on a video track (`:text add`).
    AddText {
        /// 0-based track index.
        track: usize,
        /// Timeline position to insert the text at, in seconds.
        at: f64,
        /// How long the text runs.
        len: TextLen,
        /// The rendered text.
        text: String,
        /// The typed style.
        style: TextStyle,
    },
    /// Edit a text segment's content and style (`:text set`).
    SetText {
        /// 0-based track index (unless the target is an id).
        track: usize,
        /// Which text segment to edit.
        target: Target,
        /// The new text.
        text: String,
        /// The new style (replaces the old one wholesale).
        style: TextStyle,
    },
    /// Add a transparent adjustment layer with an empty effect stack on a
    /// video track (`:adjustment add`).
    AddAdjustment {
        /// 0-based track index.
        track: usize,
        /// Timeline position to insert the layer at, in seconds.
        at: f64,
        /// How long the layer runs.
        len: AdjustmentLen,
    },
    /// Insert a video and an audio clip as one linked pair in a single undo
    /// entry. The model allocates the link id; both clips share one id and
    /// start at `at` on their tracks.
    AddLinked {
        /// 0-based video track index.
        track: usize,
        /// 0-based audio track index.
        audio_track: usize,
        /// Timeline position to insert at, in seconds.
        at: f64,
        /// The video clip template (asset and source span).
        video: Segment,
        /// The audio clip template (asset and source span).
        audio: Segment,
    },
    /// Link two or more existing clips on distinct tracks into one group.
    Link {
        /// Clip ids to group (at least two, one per track).
        clips: Vec<u32>,
    },
    /// Remove a clip from its link group (a two-member group clears both;
    /// a larger group keeps the rest linked).
    Unlink {
        /// Clip id to detach.
        clip: u32,
    },
    /// Step back one history entry (`u`, `:undo`).
    Undo,
    /// Re-apply the newest undone entry (`:redo`).
    Redo,
}

/// The one ordered catalog table: slot, match pattern and sample action.
///
/// Each row supplies all three, so [`Action::slot`], [`SLOTS`] and
/// [`sample_actions`] cannot disagree: a new `Action` variant is a
/// non-exhaustive `match` here until it gets a row, and the row carries the
/// wire sample with it. The parity tests still check
/// `sample_actions().len() == SLOTS` and `sample[i].slot() == i`, which catches
/// a duplicated or out-of-order slot.
macro_rules! action_table {
    ( $( $slot:literal => $pat:pat => $sample:expr ),+ $(,)? ) => {
        impl Action {
            /// The catalog's slot number, in `0..SLOTS`. The table below is
            /// the single source: the exhaustive `match` makes a new variant a
            /// compile error until it has a row, and that row also provides its
            /// [`sample_actions`] entry.
            pub fn slot(&self) -> usize {
                match self {
                    $( $pat => $slot, )*
                }
            }
        }

        /// How many slots the catalog has — the coverage tests assert exactly
        /// this many are reachable from each spelling.
        pub const SLOTS: usize = [ $( $slot ),+ ].len();

        /// One representative action per [`Action::slot`], in slot order,
        /// generated from the same table as [`Action::slot`]. Shared by the
        /// core wire test and the protocol's wire walk, so a new variant cannot
        /// be covered in one place and missed in the other. The CLI/`:cmd`
        /// parity tests keep their own command lists because they test a
        /// different spelling.
        #[doc(hidden)]
        pub fn sample_actions() -> Vec<Action> {
            vec![ $( $sample ),+ ]
        }
    };
}

action_table! {
    0 => Action::TrimIn { .. } => Action::TrimIn {
        track: 0,
        at: 1.0,
        ripple: false,
        target: None,
    },
    1 => Action::TrimOut { .. } => Action::TrimOut {
        track: 0,
        at: 1.0,
        ripple: true,
        target: None,
    },
    2 => Action::Split { .. } => Action::Split { track: 0, at: 1.5 },
    3 => Action::InsertGap { .. } => Action::InsertGap {
        track: 0,
        at: 2.0,
        len: GapLen::Frames(12),
    },
    4 => Action::Delete { .. } => Action::Delete {
        track: 0,
        target: Target::At(1.0),
        ripple: false,
    },
    5 => Action::Yank { .. } => Action::Yank {
        track: 0,
        target: Target::Clip(1),
    },
    6 => Action::Paste { .. } => Action::Paste {
        track: 0,
        at: 3.0,
        ripple: false,
        segment: Some(Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        })),
    },
    7 => Action::SetSpeed { .. } => Action::SetSpeed {
        track: 0,
        clip: 1,
        rate: Seconds::new(30000, 1001),
    },
    8 => Action::Extend { .. } => Action::Extend {
        track: 0,
        target: Target::Segment(1),
        edge: Edge::Out,
        to: 4.0,
        ripple: false,
    },
    9 => Action::PurgeStumps { .. } => Action::PurgeStumps { track: None },
    10 => Action::TrackAdd { .. } => Action::TrackAdd {
        kind: TrackKind::Video,
    },
    11 => Action::TrackMute { .. } => Action::TrackMute { track: 0 },
    12 => Action::TrackRm { .. } => Action::TrackRm { track: 1 },
    13 => Action::AssetRm { .. } => Action::AssetRm { id: 1 },
    14 => Action::Undo => Action::Undo,
    15 => Action::Redo => Action::Redo,
    16 => Action::Transition { .. } => Action::Transition {
        track: 0,
        at: 2.0,
        kind: Some(TransitionKind::Dip {
            color: crate::timeline::Rgb::WHITE,
        }),
        len: Some(TransitionLen::Frames(12)),
    },
    17 => Action::AddEffect { .. } => Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::eq(0.0, 1.0, 1.0),
        index: None,
    },
    18 => Action::RemoveEffect { .. } => Action::RemoveEffect {
        track: 0,
        clip: 1,
        index: Some(0),
    },
    19 => Action::ClearEffects { .. } => Action::ClearEffects { track: 0, clip: 1 },
    20 => Action::DeleteRange { .. } => Action::DeleteRange {
        track: 0,
        start: 0,
        end: 1,
        ripple: true,
    },
    21 => Action::YankRange { .. } => Action::YankRange {
        track: 0,
        start: 0,
        end: 1,
    },
    22 => Action::PasteRange { .. } => Action::PasteRange { track: 0, at: 3.0 },
    23 => Action::AnnotationAdd { .. } => Action::AnnotationAdd {
        anchor: Anchor::Source {
            source: crate::annotation::SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        kind: AnnotationKind::Note {
            text: "note".into(),
        },
    },
    24 => Action::AnnotationRemove { .. } => Action::AnnotationRemove { id: 1 },
    25 => Action::AnnotationResolve { .. } => Action::AnnotationResolve { id: 1 },
    26 => Action::AnnotationAddAt { .. } => Action::AnnotationAddAt {
        track: 0,
        at: 1.0,
        to: None,
        kind: AnnotationKind::Marker { text: None },
    },
    27 => Action::EffectKey { .. } => Action::EffectKey {
        track: 0,
        clip: 1,
        at: 1.0,
        params: EffectKeyParams::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        },
        ease: Ease::Smoothstep,
    },
    28 => Action::AnnotationAddSequence { .. } => Action::AnnotationAddSequence {
        at: 1.0,
        kind: AnnotationKind::Marker {
            text: Some("chapter".into()),
        },
    },
    29 => Action::AnnotationRetitle { .. } => Action::AnnotationRetitle {
        id: 1,
        text: "new title".into(),
    },
    30 => Action::TrackSync { .. } => Action::TrackSync {
        track: 0,
        sync: false,
    },
    31 => Action::AddText { .. } => Action::AddText {
        track: 0,
        at: 1.0,
        len: TextLen::Frames(30),
        text: "title".into(),
        style: TextStyle::default(),
    },
    32 => Action::SetText { .. } => Action::SetText {
        track: 0,
        target: Target::Clip(1),
        text: "new title".into(),
        style: TextStyle::default(),
    },
    33 => Action::AnnotationRetarget { .. } => Action::AnnotationRetarget {
        id: 1,
        anchor: Anchor::Sequence {
            time: Seconds::from_integer(0),
        },
    },
    34 => Action::ReplaceRange { .. } => Action::ReplaceRange {
        track: 0,
        start: 0.0,
        end: 1.0,
        segments: vec![Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        })],
    },
    35 => Action::SplitAll { .. } => Action::SplitAll { at: 1.5 },
    36 => Action::AddAdjustment { .. } => Action::AddAdjustment {
        track: 0,
        at: 1.0,
        len: AdjustmentLen::Frames(30),
    },
    37 => Action::AddLinked { .. } => Action::AddLinked {
        track: 0,
        audio_track: 1,
        at: 1.0,
        video: Segment::Clip(Clip::new(
            0,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        audio: Segment::Clip(Clip::new(
            0,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
    },
    38 => Action::Link { .. } => Action::Link { clips: vec![1, 2] },
    39 => Action::Unlink { .. } => Action::Unlink { clip: 1 },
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

pub use run::{run_action, track_label};

pub use parse::{
    AnnotationAddArgs, BOOL_FLAGS, EFFECT_USAGE, EffectArgs, ExpectArgs, Flags,
    OPTIONAL_BOOL_FLAGS, ParseDefaults, ParseError, SHORT_FLAGS, SpeedPercent, TRACK_USAGE,
    annotation_add, effect_from_args, expect_from_args, normalize_time_ranges, parse,
    parse_dip_color, parse_ease, parse_speed_percent, parse_time_ranges, parse_tokens, split_args,
};
pub use register::{REGISTER_VERSION, Register, RegisterEntry};

// ------------------------------------------------------------ parsing

#[cfg(test)]
mod tests;
