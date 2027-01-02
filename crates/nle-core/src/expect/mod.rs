//! Expectations: what an annotation says a finished render must show.
//!
//! An expectation is a typed predicate anchored to a timeline range. The
//! payload lives in the `AnnotationKind::Expectation` variant, so a note
//! cannot carry a tolerance and an expectation cannot exist without a check —
//! the "illegal state" is unrepresentable, not guarded against at run time.
//!
//! Results are **computed**, never stored: [`evaluate`] is a pure function of
//! `(project, report, annotation)`, and [`evaluate_with`] only adds a pure
//! [`AnalysisSource`] view (transcripts and
//! products) for the checks that read stored analysis. A pass cannot
//! outlive the render it describes. Either reads a [`RenderReport`] and the
//! project; neither spawns a process, touches a socket or decodes a frame.
//! Asset-only `cam`/`absent` and `no_sliver` are report-only; the crop, word,
//! subject and group checks need the project's effects and probes — those are
//! refused as unverifiable when the report was rendered from another revision.
//!
//! Resolving an expectation (`AnnotationStatus::Resolved`) **acknowledges** a
//! verdict; it is not a waiver. [`evaluate`] still runs the check, still lets
//! it fail, and copies the status into the outcome, so a reader can tell
//! "known and accepted" from "not looked at yet".

use crate::analysis::AnalysisSource;
use crate::project::Project;
use crate::report::{FrameSpan, RenderReport};
use crate::time::Seconds;

mod catalog;
mod crop_stable;
mod evaluate;
mod geometry;
mod report;
mod run;
mod source;
mod subject;
mod types;
mod words;
mod work_in_frame;

pub use catalog::{
    CATALOG_VERSION, CatalogCheck, CatalogEntry, CatalogKind, CatalogVerdict,
    MAX_AUDIO_LEVEL_MILLIONTHS, MAX_CATALOG_PRODUCT_BYTES, catalog, evaluate_catalog,
};
pub use evaluate::{evaluate, evaluate_with};
pub use types::{
    CheckOutcome, CheckReport, CheckResult, CheckSummary, Expectation, ReportRef, TimeRange,
};

/// Everything a check needs, resolved once. `sections` covers the checked
/// frames, so no check has to walk the whole map or handle holes itself.
struct Ctx<'a> {
    project: &'a Project,
    report: &'a RenderReport,
    sequence: u32,
    /// The anchor's whole timeline span (before tolerance trimming).
    span: (Seconds, Seconds),
    f0: i64,
    f1: i64,
    sections: Vec<Section<'a>>,
    /// The project's analysis stores (empty for a report-only [`evaluate`]).
    analysis: &'a dyn AnalysisSource,
}

/// One slice of the checked frame range inside one report span:
/// `(first frame, last frame exclusive, span)`.
type Section<'a> = (i64, i64, &'a FrameSpan);

fn failed(mut out: CheckOutcome, detail: String) -> CheckOutcome {
    out.result = CheckResult::Fail;
    out.detail = Some(detail);
    out
}

fn passed(mut out: CheckOutcome) -> CheckOutcome {
    out.result = CheckResult::Pass;
    out
}

#[cfg(test)]
mod tests;
