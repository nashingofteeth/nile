//! The expectation payload, the verdicts it produces, and the report a check
//! ran against.

use serde::{Deserialize, Serialize};

use crate::annotation::AnnotationStatus;
use crate::report::RenderReport;
use crate::time::{Seconds, rational_ser};

fn default_move_pct() -> f64 {
    25.0
}

fn yes() -> bool {
    true
}

fn default_margin_pct() -> f64 {
    5.0
}

fn one() -> f64 {
    1.0
}

fn default_min_frames() -> i64 {
    2
}

/// One check an annotation states about a render. Field names are wire-visible
/// (they are what a hand-edited `nile.json` or the `--expect` flag writes).
///
/// The payload is part of project v17: a build that predates it rejects the
/// file by version before it could misread the variant, and `deny_unknown_fields`
/// keeps a same-version payload from being read with a field it does not know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "check", rename_all = "snake_case", deny_unknown_fields)]
pub enum Expectation {
    /// Every checked frame's topmost picture is this asset (or a member of
    /// this media group).
    Cam {
        /// The asset that must be topmost; set exactly one of `asset`/`group`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<u32>,
        /// The media group whose members may be topmost; set exactly one of
        /// `asset`/`group`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<u32>,
        /// Frames trimmed from each end of the anchor before checking, so a
        /// one-frame boundary sliver does not fail the shot.
        #[serde(default)]
        tolerance_frames: i64,
    },
    /// The crop window on the checked material never moves faster than
    /// `max_move_pct_per_sec` percentage points per second. Units:
    /// `Effect::Crop` stores `x`/`y`/`w`/`h` as percentages of the picture,
    /// so the rate is percentage points per second of clip-relative timeline
    /// time.
    CropStable {
        /// Maximum window movement, in percentage points per second.
        #[serde(default = "default_move_pct")]
        max_move_pct_per_sec: f64,
        /// A moving window may pan but must not change size.
        #[serde(default = "yes")]
        hold_size: bool,
    },
    /// Every checked crop window keeps `margin_pct` percent of the picture on
    /// all four sides (`x >= m`, `y >= m`, `x + w <= 100 - m`, …).
    WorkInFrame {
        /// Required margin around the crop window, as a percentage.
        #[serde(default = "default_margin_pct")]
        margin_pct: f64,
    },
    /// Every visible subject box in the checked render stays inside the
    /// clip's crop window with `margin_pct` of that window on every side.
    ///
    /// `product` is the `a1-…` address of a `subject_boxes` product for
    /// `asset`; `label` (and optionally `subject_id`) selects which boxes are
    /// checked. The product's sample grid is consulted for each output frame
    /// through the render report, so this checks the delivered picture, not
    /// the clip plan.
    SubjectInFrame {
        /// The `a1-…` address of the `subject_boxes` product to check.
        product: String,
        /// Asset the product was computed for.
        asset: u32,
        /// Detector label selecting which boxes are checked.
        label: String,
        /// Tracker id, when only one subject is checked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject_id: Option<String>,
        /// Required margin inside the crop window, as a percentage.
        #[serde(default = "default_margin_pct")]
        margin_pct: f64,
        /// Minimum detector confidence for a box to count.
        #[serde(default)]
        min_confidence: f64,
        /// Frames trimmed from each end of the anchor before checking.
        #[serde(default)]
        tolerance_frames: i64,
    },
    /// At least `min_coverage` of the checked frames carry unmuted audio, or
    /// with a transcript hash, of the relevant words are whole.
    ///
    /// Without `transcript` this is an audio-coverage test: it proves audio is
    /// not cut short, not that the words are there. With a transcript hash it
    /// checks whole words instead: every word the span shows must be complete
    /// in one shown clip or transition side (see
    /// [`evaluate_with`](super::evaluate_with)). The transcript's asset must
    /// be shown in the anchored span, or the check is
    /// unverifiable; a missing/corrupt transcript, an absent asset or a silent
    /// asset is unverifiable too, never a panic.
    WordsComplete {
        /// Fraction of checked frames that must carry whole words/audio.
        #[serde(default = "one")]
        min_coverage: f64,
        /// Transcript hash selecting the word timing; absent = audio coverage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transcript: Option<String>,
    },
    /// No checked frame shows this asset (or a member of this media group).
    /// `black: true` additionally refuses black frames (and a blend's black
    /// side), so it may stand alone: "no black anywhere". One of
    /// `asset`/`group`/`black` must be present.
    Absent {
        /// The asset that must not be seen; at most one of `asset`/`group`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<u32>,
        /// The media group whose members must not be seen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<u32>,
        /// Also refuse black frames.
        #[serde(default)]
        black: bool,
        /// Frames trimmed from each end of the anchor before checking.
        #[serde(default)]
        tolerance_frames: i64,
    },
    /// No visible run of one clip (or blend, or black) overlapping the anchor
    /// is shorter than `min_frames`: a one-frame stump is a cut artifact.
    NoSliver {
        /// Shortest visible run allowed, in frames.
        #[serde(default = "default_min_frames")]
        min_frames: i64,
        /// Measure only runs whose topmost clip carries this asset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<u32>,
    },
}

impl Expectation {
    /// The wire name of the check (`cam`, `crop_stable`, …).
    pub fn name(&self) -> &'static str {
        match self {
            Expectation::Cam { .. } => "cam",
            Expectation::CropStable { .. } => "crop_stable",
            Expectation::WorkInFrame { .. } => "work_in_frame",
            Expectation::SubjectInFrame { .. } => "subject_in_frame",
            Expectation::WordsComplete { .. } => "words_complete",
            Expectation::Absent { .. } => "absent",
            Expectation::NoSliver { .. } => "no_sliver",
        }
    }

    /// Why this payload cannot be persisted or evaluated, or `None`.
    ///
    /// Also re-run on load: a hand-edited project is refused with the same
    /// message `add_annotation` gives, never evaluated as if it were valid.
    pub fn validation_error(&self) -> Option<&'static str> {
        match self {
            Expectation::Cam {
                asset,
                group,
                tolerance_frames,
            } => {
                if asset.is_some() == group.is_some() {
                    return Some("set exactly one of `asset` or `group`");
                }
                if *tolerance_frames < 0 {
                    return Some("tolerance_frames must be >= 0");
                }
                None
            }
            Expectation::Absent {
                asset,
                group,
                black,
                tolerance_frames,
            } => {
                // `black` alone is a valid check ("nothing black"), so only
                // the two asset selectors conflict with each other.
                if asset.is_some() && group.is_some() {
                    return Some("set at most one of `asset` or `group`");
                }
                if asset.is_none() && group.is_none() && !black {
                    return Some("nothing to be absent: name an asset, a group, or `black`");
                }
                if *tolerance_frames < 0 {
                    return Some("tolerance_frames must be >= 0");
                }
                None
            }
            Expectation::CropStable {
                max_move_pct_per_sec,
                ..
            } => {
                if !max_move_pct_per_sec.is_finite() || *max_move_pct_per_sec < 0.0 {
                    return Some("max_move_pct_per_sec must be finite and >= 0");
                }
                None
            }
            Expectation::WorkInFrame { margin_pct } => {
                if !margin_pct.is_finite() || !(0.0..=50.0).contains(margin_pct) {
                    return Some("margin_pct must be between 0 and 50");
                }
                None
            }
            Expectation::SubjectInFrame {
                product,
                label,
                subject_id,
                margin_pct,
                min_confidence,
                tolerance_frames,
                ..
            } => {
                if !crate::analysis::is_product_hash(product) {
                    return Some("product must be an a1-… content hash");
                }
                if label.trim().is_empty() {
                    return Some("label must name a detector class");
                }
                if subject_id.as_deref() == Some("") {
                    return Some("subject_id must not be empty");
                }
                if !margin_pct.is_finite() || !(0.0..=50.0).contains(margin_pct) {
                    return Some("margin_pct must be between 0 and 50");
                }
                if !min_confidence.is_finite() || !(0.0..=1.0).contains(min_confidence) {
                    return Some("min_confidence must be between 0 and 1");
                }
                if *tolerance_frames < 0 {
                    return Some("tolerance_frames must be >= 0");
                }
                None
            }
            Expectation::WordsComplete {
                min_coverage,
                transcript,
            } => {
                if !min_coverage.is_finite() || !(0.0..=1.0).contains(min_coverage) {
                    return Some("min_coverage must be between 0 and 1");
                }
                if let Some(hash) = transcript
                    && !crate::analysis::is_transcript_hash(hash)
                {
                    return Some("transcript must be a t1-… content hash");
                }
                None
            }
            Expectation::NoSliver { min_frames, .. } => {
                if *min_frames < 1 {
                    return Some("min_frames must be >= 1");
                }
                None
            }
        }
    }

    /// Frames trimmed from each end of the anchor (0 for the checks that do
    /// not take a tolerance).
    pub(super) fn tolerance(&self) -> i64 {
        match self {
            Expectation::Cam {
                tolerance_frames, ..
            }
            | Expectation::Absent {
                tolerance_frames, ..
            }
            | Expectation::SubjectInFrame {
                tolerance_frames, ..
            } => *tolerance_frames,
            _ => 0,
        }
    }

    /// Does evaluating this check need the project as well as the report?
    /// A group resolves through the project, so a group edited after the
    /// render makes the check describe a different set of assets.
    pub(super) fn needs_project(&self) -> bool {
        match self {
            Expectation::Cam { group, .. } | Expectation::Absent { group, .. } => group.is_some(),
            Expectation::CropStable { .. }
            | Expectation::WorkInFrame { .. }
            | Expectation::SubjectInFrame { .. }
            | Expectation::WordsComplete { .. } => true,
            Expectation::NoSliver { .. } => false,
        }
    }
}

/// The verdict for one expectation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    /// The expectation held.
    Pass,
    /// The expectation was violated.
    Fail,
    /// The question cannot be answered from this report (stale revision,
    /// vanished anchor, a payload that names a feature with no store yet).
    Unverifiable,
}

/// A timeline range on the check report's wire shape.
///
/// JSON is `{ "start": "10/1", "end": "20/1" }` — the project's exact
/// rational strings, not floats, because this is public wire data: a client
/// must be able to map a verdict back onto the timeline without drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    /// Inclusive start on the timeline, in exact seconds.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Exclusive end on the timeline, in exact seconds.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
}

/// What one expectation said about one render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckOutcome {
    /// Id of the checked annotation.
    pub id: u32,
    /// The check's name (`cam`, `crop_stable`, …). A `String`, not a shared
    /// enum, because [`evaluate`](super::evaluate) also answers for a note or
    /// marker and the reply has to round-trip through both serde directions.
    pub check: String,
    /// The annotation's review state when it was checked. Resolving
    /// **acknowledges** a result; it is not a waiver — the check still runs
    /// and can still fail, and this field is how a reader tells "known and
    /// accepted" from "not yet looked at". A future `--open-only` filters on
    /// it.
    pub status: AnnotationStatus,
    /// The verdict.
    pub result: CheckResult,
    /// The anchor's timeline span, when it still resolves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<TimeRange>,
    /// The half-open output frame range actually checked (after tolerance).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<(i64, i64)>,
    /// Why the verdict is what it is, when there is something to say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl CheckOutcome {
    pub(super) fn new(id: u32, check: &'static str, status: AnnotationStatus) -> Self {
        Self {
            id,
            check: check.to_string(),
            status,
            result: CheckResult::Unverifiable,
            span: None,
            frames: None,
            detail: None,
        }
    }
}

/// The report a check ran against, copied out so the result is self-describing
/// once the sidecar is gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportRef {
    /// Output path the report described.
    pub output: String,
    /// Sequence that was rendered.
    pub sequence: u32,
    /// Project revision at render time.
    pub revision: u64,
    /// Decoded frames in the output.
    pub frame_count: i64,
}

impl ReportRef {
    /// Copy the identifying fields out of a render report.
    pub fn of(report: &RenderReport) -> Self {
        Self {
            output: report.output.clone(),
            sequence: report.sequence,
            revision: report.revision,
            frame_count: report.frame_count,
        }
    }
}

/// How many checks landed in each bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CheckSummary {
    /// Checks that passed.
    pub pass: usize,
    /// Checks that failed.
    pub fail: usize,
    /// Checks that could not be answered.
    pub unverifiable: usize,
}

/// Every checked expectation for one sequence's render. The sequence is the
/// report's own (`report().sequence`), so a copy cannot drift from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckReport {
    /// The render the checks ran against.
    pub report: ReportRef,
    /// One outcome per checked expectation.
    pub checks: Vec<CheckOutcome>,
    /// Counts per verdict.
    pub summary: CheckSummary,
}

impl CheckReport {
    /// Summarise `checks` against `report`. The caller decides which
    /// annotations belong to the report's sequence; an expectation on another
    /// sequence fails inside [`evaluate`](super::evaluate) rather than being
    /// silently skipped.
    pub fn new(report: &RenderReport, checks: Vec<CheckOutcome>) -> Self {
        let mut summary = CheckSummary::default();
        for check in &checks {
            match check.result {
                CheckResult::Pass => summary.pass += 1,
                CheckResult::Fail => summary.fail += 1,
                CheckResult::Unverifiable => summary.unverifiable += 1,
            }
        }
        Self {
            report: ReportRef::of(report),
            checks,
            summary,
        }
    }

    /// The render reference the checks ran against.
    pub fn report(&self) -> &ReportRef {
        &self.report
    }

    /// The rendered sequence: the report's own, never a second copy.
    pub fn sequence(&self) -> u32 {
        self.report.sequence
    }

    /// The individual check outcomes.
    pub fn checks(&self) -> &[CheckOutcome] {
        &self.checks
    }

    /// Counts per verdict.
    pub fn summary(&self) -> &CheckSummary {
        &self.summary
    }
}
