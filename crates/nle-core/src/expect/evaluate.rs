//! The dispatch from an annotation's expectation to its check family, and the
//! frame-range/context resolution every check shares.

use crate::analysis::{AnalysisSource, EmptyAnalysis};
use crate::annotation::{Annotation, AnnotationKind};
use crate::project::Project;
use crate::report::{RenderReport, frame_edge};
use crate::time::Seconds;

use super::crop_stable::check_crop_stable;
use super::report::{check_absent, check_cam};
use super::run::check_no_sliver;
use super::subject::{SubjectCheck, check_subject_in_frame};
use super::words::check_words_complete;
use super::work_in_frame::check_work_in_frame;
use super::{CheckOutcome, Ctx, Expectation, Section, TimeRange, failed};

/// Evaluate one annotation's expectation against one render.
///
/// A note or marker has no expectation to check and comes back unverifiable;
/// front-ends should filter by [`AnnotationKind`] first.
pub fn evaluate(project: &Project, report: &RenderReport, annotation: &Annotation) -> CheckOutcome {
    evaluate_with(project, report, annotation, &EmptyAnalysis)
}

/// [`evaluate`] with the project's analysis stores, for the checks that read a
/// stored product.
///
/// The analysis view is a parameter, not a path: [`evaluate`] stays a pure
/// function of its three arguments (report-only callers use [`EmptyAnalysis`]
/// and a transcript/product hash comes back unverifiable), while the
/// CLI/TUI/protocol seam passes `nle_store::AnalysisStores::at(project_path)`. A missing or corrupt
/// product is a detail on an unverifiable outcome, never an error that aborts
/// the report.
pub fn evaluate_with(
    project: &Project,
    report: &RenderReport,
    annotation: &Annotation,
    analysis: &dyn AnalysisSource,
) -> CheckOutcome {
    let expect = match &annotation.kind {
        AnnotationKind::Expectation { expect } => expect,
        _ => {
            let mut out = CheckOutcome::new(annotation.id, annotation.label(), annotation.status);
            out.detail = Some("not an expectation".to_string());
            return out;
        }
    };
    let mut out = CheckOutcome::new(annotation.id, expect.name(), annotation.status);

    if annotation.sequence != report.sequence {
        return failed(
            out,
            format!(
                "rendered sequence #{}, not #{}",
                report.sequence, annotation.sequence
            ),
        );
    }
    let Some(span) = project.annotation_span(annotation) else {
        out.detail = Some("anchor no longer resolves".to_string());
        return out;
    };
    out.span = Some(TimeRange {
        start: span.0,
        end: span.1,
    });

    let (start, wanted) = match checked_frame_range(&span, &report.fps, expect.tolerance().max(0)) {
        Ok(range) => range,
        Err(detail) => {
            out.detail = Some(detail);
            return out;
        }
    };
    // `frame_count` is probed from the finished file; the map is planned from
    // the project. A truncated export must not pass on frames that are not
    // there, so the checked range stops at the real last frame.
    let end = wanted.min(report.frame_count);
    if end <= start || end < wanted {
        out.frames = Some((start, end.max(start)));
        return failed(
            out,
            format!(
                "render has {} frame(s); the checked span needs frames {start}..{wanted}",
                report.frame_count
            ),
        );
    }
    out.frames = Some((start, end));

    // The report carries no effects or probes, so a project-dependent check
    // on a render of another revision would describe a timeline that is gone.
    if expect.needs_project() && report.revision != project.revision {
        out.detail = Some(format!(
            "project is at r{}, render at r{}; re-export",
            project.revision, report.revision
        ));
        return out;
    }
    let sections = match sections(report, start, end) {
        Ok(sections) => sections,
        Err(frame) => {
            return failed(out, format!("no frame map entry covers frame {frame}"));
        }
    };
    let ctx = Ctx {
        project,
        report,
        sequence: annotation.sequence,
        span,
        f0: start,
        f1: end,
        sections,
        analysis,
    };

    match expect {
        Expectation::Cam {
            asset,
            group,
            tolerance_frames: _,
        } => check_cam(&ctx, out, asset, group),
        Expectation::Absent {
            asset,
            group,
            black,
            tolerance_frames: _,
        } => check_absent(&ctx, out, asset, group, *black),
        Expectation::NoSliver { min_frames, asset } => {
            check_no_sliver(&ctx, out, *min_frames, asset)
        }
        Expectation::CropStable {
            max_move_pct_per_sec,
            hold_size,
        } => check_crop_stable(&ctx, out, *max_move_pct_per_sec, *hold_size),
        Expectation::WorkInFrame { margin_pct } => check_work_in_frame(&ctx, out, *margin_pct),
        Expectation::SubjectInFrame {
            product,
            asset,
            label,
            subject_id,
            margin_pct,
            min_confidence,
            tolerance_frames: _,
        } => {
            let check = SubjectCheck {
                product,
                asset: *asset,
                label,
                subject_id: subject_id.as_deref(),
                margin: *margin_pct,
                min_confidence: *min_confidence,
            };
            check_subject_in_frame(&ctx, out, &check)
        }
        Expectation::WordsComplete {
            min_coverage,
            transcript,
        } => check_words_complete(&ctx, out, *min_coverage, transcript),
    }
}

fn checked_frame_range(
    span: &(Seconds, Seconds),
    fps: &Seconds,
    tolerance: i64,
) -> Result<(i64, i64), String> {
    let Some((start, end)) = frame_range(span, fps) else {
        return Err("anchor frame range overflows i64".to_string());
    };
    let Some((start, wanted)) = start.checked_add(tolerance).zip(end.checked_sub(tolerance)) else {
        return Err(format!(
            "tolerance_frames {tolerance} exceeds the anchor frame range"
        ));
    };
    if wanted <= start {
        return Err(format!(
            "tolerance_frames {tolerance} leaves no frames to check"
        ));
    }
    Ok((start, wanted))
}

/// The report's spans intersected with `[f0, f1)`, or the first frame the map
/// does not cover. `validate` only requires spans to be ordered, not packed,
/// so a hand-edited report can still have a hole; that is a failed check, not
/// a silent skip.
fn sections(report: &RenderReport, f0: i64, f1: i64) -> Result<Vec<Section<'_>>, i64> {
    let mut out = Vec::new();
    let mut at = f0;
    for span in &report.frame_map {
        let span_end = span.start_frame + span.frames;
        if span_end <= at {
            continue;
        }
        if span.start_frame >= f1 {
            break;
        }
        if span.start_frame > at {
            return Err(at);
        }
        let end = span_end.min(f1);
        out.push((at, end, span));
        at = end;
        if at >= f1 {
            break;
        }
    }
    if at < f1 { Err(at) } else { Ok(out) }
}

/// The anchor's output frames, using the report builder's own rounding
/// ([`frame_edge`]) — a second quantiser here would disagree with the map by a
/// frame on 29.97 material. A point is one frame; a range that rounds to zero
/// width widens to one frame rather than vanishing.
fn frame_range(span: &(Seconds, Seconds), fps: &Seconds) -> Option<(i64, i64)> {
    let (start, end) = *span;
    let first = frame_edge(&start, fps);
    if start == end {
        return Some((first, first.checked_add(1)?));
    }
    let last = frame_edge(&end, fps);
    Some((first, last.max(first.checked_add(1)?)))
}
