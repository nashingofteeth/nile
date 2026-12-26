//! The `Mode` payloads and the panel/session state they carry. They live
//! beside `mod.rs` so the mode enum stays readable; `App` itself stays in
//! `mod.rs`, which is what lets the key modes see its private fields without
//! annotations (privacy is ancestor-visible).

use serde::{Deserialize, Serialize};

use nle_core::expect::CheckResult;
use nle_core::timeline::TransitionKind;
use nle_core::{Armed, HistoryEntry, Seconds};

/// Job-queue panel state: the selected row. "Panel open" and the cursor
/// travel together, like the other panels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct JobsState {
    pub sel: usize,
}

/// Intent-review panel state: stored summaries, the selected row, the cached
/// selected preview/evidence and an optional note/reject composer.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct IntentsState {
    pub items: Vec<nle_protocol::IntentSummary>,
    pub sel: usize,
    pub review: IntentReview,
    pub composer: Option<IntentComposer>,
}

/// The selected proposal's read-only preview, or why it refused.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum IntentReview {
    /// No reviewable proposal selected (empty list or decided row).
    #[default]
    None,
    /// The hypothetical preview outcome and evidence bundle.
    Ready(Box<nle_core::PreviewOutcome>),
    /// The preview refused (a stale baseline or a model error).
    Refused(String),
}

/// A one-line reviewer input opened from the intents panel.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IntentComposer {
    pub id: u64,
    pub kind: IntentComposerKind,
    pub text: String,
}

/// Which intent write the composer commits on Enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntentComposerKind {
    /// Save a reviewer note without changing lifecycle state.
    Note,
    /// Reject the intent, storing the text as the rejection reason.
    Reject,
}

impl IntentComposerKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Reject => "reject reason",
        }
    }
}

/// Sequence-switcher panel state: a snapshot of every sequence's rows and
/// the selected row. The snapshot is taken on open and on `r`; the panel
/// holds no `&Sequence`, so an edit or switch cannot leave a dangling borrow
/// across the input/render boundary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SequencesState {
    pub rows: Vec<SequenceRow>,
    pub sel: usize,
    /// Active `/` search query; `None` when not searching.
    pub query: Option<String>,
    /// Pending numeric chord: digits then Enter switches to this sequence id.
    pub goto: Option<u32>,
}

/// One preformatted row: the same `line` `:sequence ls` prints, plus a
/// compact detail block for the selected row. Formatting once, beside the
/// command's formatter, keeps the list and the panel from drifting.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SequenceRow {
    pub id: u32,
    pub name: String,
    pub line: String,
    pub details: String,
}

/// Settings panel state: the selected field row. Values are read live from
/// the active sequence on render/key; the panel holds no copy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SettingsState {
    pub sel: usize,
}

/// Marker mode state: the open title composer, if any. The panel itself
/// follows the playhead — it holds no independent cursor, so every timeline
/// navigation key keeps its Normal meaning.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MarkersState {
    /// The selected marker id, independent of the playhead. Up/Down set it;
    /// Enter jumps to it. `None` follows the marker under the playhead.
    pub sel: Option<u32>,
    pub composer: Option<MarkerComposer>,
}

/// The marker-title editor. New freezes `at` so playback/seek keys cannot
/// move the timestamp while the text is typed; Edit targets an annotation id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MarkerComposer {
    /// A new sequence-level point marker.
    New {
        /// Frozen timeline position in seconds.
        at: f64,
        /// In-progress title; empty is a bare marker.
        text: String,
    },
    /// An existing marker's title.
    Edit {
        /// Annotation id.
        id: u32,
        /// In-progress title; empty clears the title.
        text: String,
    },
}

/// History-review panel state: a snapshot of one sequence's log and the
/// selected row. The snapshot is taken on open and on `r`; the panel never
/// writes, so there is no live coupling to the stacks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoryState {
    pub sequence: u32,
    pub entries: Vec<HistoryEntry>,
    pub sel: usize,
}

/// Visual segment selection on one track. `anchor` and `cursor` are segment
/// indices; the selected set is the inclusive range between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VisualState {
    pub track: usize,
    pub anchor: usize,
    pub cursor: usize,
}

/// Text-based transcript selection over one stored transcript. `anchor` and
/// `cursor` are 0-based word indices; `None` means the single word under the
/// cursor. The transcript is already loaded, so the panel needs no I/O to
/// render or map a selection.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TranscriptState {
    pub hash: String,
    pub transcript: nle_core::Transcript,
    pub cursor: usize,
    pub anchor: Option<usize>,
    pub track: usize,
}

impl TranscriptState {
    /// Inclusive selected word range and the 0-based indices behind it.
    pub(crate) fn selection(&self) -> (usize, usize) {
        let anchor = self.anchor.unwrap_or(self.cursor);
        (anchor.min(self.cursor), anchor.max(self.cursor))
    }

    /// The core selection value for the current cursor/anchor.
    pub(crate) fn word_selection(&self) -> nle_core::transcript_edit::WordSelection {
        let (first, last) = self.selection();
        nle_core::transcript_edit::WordSelection::new(first, last)
            .expect("min/max of two indices is an ordered word selection")
    }
}

/// Extend-mode session state. All bounds are timeline seconds; `hi` is
/// `None` for unbounded ranges (gap extension past the end). `mat` is
/// the asset-material span for display (clip-armed only — gaps have no
/// material). `preview_off`/`preview_speed` translate the monitor clock
/// through the exact rational helpers (`preview_clock_at`/`preview_timeline_at`):
/// `mpv = (playhead - off) × speed`, `playhead = off + mpv / speed`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExtendState {
    /// The track the armed boundary lives on.
    pub track: usize,
    pub armed: Armed,
    pub edge_pos: f64,
    pub ripple: bool,
    pub lo: f64,
    pub hi: Option<f64>,
    pub mat: Option<(f64, f64)>,
    /// Exact timeline position of the preview's zero clock.
    pub preview_off: Seconds,
    /// Exact source seconds per timeline second (the clip's rate); 1 for black.
    pub preview_speed: Seconds,
}

/// Media-pool panel state: the selected row, the preview clock (asset
/// seconds), and the timeline playhead to restore on close. A `Mode` variant
/// so "pool is open" and its selection can't drift apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PoolState {
    pub sel: usize,
    pub pos: f64,
    pub resume: f64,
}

/// Source in/out marks for one pooled asset. Session state; marks are keyed
/// by asset id so switching rows never applies one file's range to another.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PoolMarks {
    pub in_at: Option<f64>,
    pub out_at: Option<f64>,
}

/// One expectation's verdict from the last `:annotation check`: what the
/// render said, and the timeline second its anchor starts at (the marker
/// row's placement comes from the report, not from a second evaluation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CheckMark {
    pub result: CheckResult,
    pub start: f64,
}

/// Which row of the transition menu is focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransitionFocus {
    Type,
    Color,
    Frames,
    Rate,
}

impl TransitionFocus {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Type => Self::Color,
            Self::Color => Self::Frames,
            Self::Frames => Self::Rate,
            Self::Rate => Self::Rate,
        }
    }

    pub(crate) fn prev(self) -> Self {
        match self {
            Self::Type => Self::Type,
            Self::Color => Self::Type,
            Self::Frames => Self::Color,
            Self::Rate => Self::Frames,
        }
    }
}

/// The single transition menu: staged type/dip color plus typed frames or
/// rate percent. Blank frames and rate keep the current duration; type changes
/// alone keep it too.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TransitionForm {
    pub id: u32,
    /// The blend's start (the action targets it).
    pub start: f64,
    /// Selected (possibly changed) kind and dip color.
    pub kind: TransitionKind,
    /// Applied kind/color, for "was" rendering and no-op detection.
    pub current_kind: TransitionKind,
    /// Dip color text (`white`, `black`, `#rrggbb`); only used for dip.
    pub color: String,
    /// Frames text (blank = keep current); pre-filled by a count.
    pub frames: String,
    /// Rate percent text (blank = keep current); `50` doubles it.
    pub rate: String,
    pub current: i64,
    pub focus: TransitionFocus,
}

/// Effects-panel state: the clip whose effects are listed, the row under the
/// cursor, and the open "add effect" form (if any). A `Mode` variant so
/// "panel is open" and its target can't drift apart.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FxState {
    pub clip: u32,
    pub sel: usize,
    pub form: Option<FxForm>,
}

/// A structured "add/edit effect" form: one string per parameter. The values
/// are typed into pre-labelled fields (no shell-style flags in the TUI), then
/// handed to `effect_from_args` — the same parser the CLI uses — so the
/// required fields and neutral defaults can't drift.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FxForm {
    pub kind: &'static str,
    pub fields: Vec<FxField>,
    pub focus: usize,
    /// `Some(index)` when the form edits an existing effect in place;
    /// `None` appends a new one.
    pub editing: Option<usize>,
    /// Scale only: keep the width/height ratio while typing (`a` toggles).
    pub lock: bool,
    /// The ratio to preserve when `lock` is on (`width / height`).
    pub aspect: f64,
    /// Effect-keyframe form target; `None` for ordinary effect forms.
    pub keyframe: Option<KeyframeForm>,
}

/// An effect-key edit/add form: the authored key being replaced (`existing_at`)
/// or `None` for a new key at the playhead. On apply the effect is replaced in
/// one undo step and the key list returns with `return_sel`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeyframeForm {
    pub clip: u32,
    pub effect: usize,
    pub existing_at: Option<nle_core::time::Seconds>,
    pub ease: nle_core::timeline::Ease,
    pub return_sel: usize,
}

/// Effect-key list state: the clip, the effect row and the selected key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EffectKeysState {
    pub clip: u32,
    pub effect: usize,
    pub sel: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FxField {
    pub label: &'static str,
    pub value: String,
    /// The applied value while editing: shown beside the blank input and used
    /// when the input is left blank.
    pub previous: Option<String>,
    pub kind: FieldKind,
    /// The letter that focuses this field. `None` for text fields, which must
    /// accept every letter as input.
    pub key: Option<char>,
    /// How `←`/`→` nudge this field; `None` for paths and toggles.
    pub nudge: Option<Nudge>,
    /// The current staged value came from a nudge rather than typed text.
    /// New crop-key forms keep a nudged height instead of snapping it.
    pub nudged: bool,
}

/// The keyboard nudge shape of one numeric form field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Nudge {
    /// Percentage with 1/10 steps and fixed outer bounds (crop constraints
    /// tighten the bounds dynamically against its window siblings).
    Percent { min: f64, max: f64 },
    /// Scalar with explicit small/coarse steps and model bounds.
    Fixed {
        small: f64,
        coarse: f64,
        min: f64,
        max: f64,
    },
    /// Clip-relative key time: small = one frame, coarse = one second.
    Time,
}

impl Nudge {
    pub(crate) const fn percent(min: f64, max: f64) -> Self {
        Self::Percent { min, max }
    }

    pub(crate) const fn fixed(small: f64, coarse: f64, min: f64, max: f64) -> Self {
        Self::Fixed {
            small,
            coarse,
            min,
            max,
        }
    }

    /// The step for a normal or coarse nudge; time resolves against fps.
    pub(crate) fn step(self, coarse: bool) -> Option<f64> {
        match self {
            Self::Percent { .. } => Some(if coarse { 10.0 } else { 1.0 }),
            Self::Fixed {
                small, coarse: big, ..
            } => Some(if coarse { big } else { small }),
            Self::Time => None,
        }
    }

    /// Fixed model bounds (crop's are refined against sibling fields).
    pub(crate) fn bounds(self) -> Option<(f64, f64)> {
        match self {
            Self::Percent { min, max } | Self::Fixed { min, max, .. } => Some((min, max)),
            Self::Time => None,
        }
    }
}

impl FxField {
    /// The string to parse: what was typed, or the previous value while
    /// editing with the input still blank.
    pub(crate) fn effective(&self) -> &str {
        let typed = self.value.trim();
        if typed.is_empty() {
            self.previous.as_deref().unwrap_or("")
        } else {
            typed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FieldKind {
    /// Decimal (percentages, eq values; `-` is allowed).
    Float,
    /// A file path (any printable character).
    Path,
    /// An on/off option: space (or its jump key) toggles it.
    Toggle,
}

/// Which two-key sequence is waiting for its second keystroke (`gg`, `dd`, `yy`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Pending {
    None,
    G,
    D,
    Y,
}
