//! Maximal runs of one picture identity, and the checks that measure them.

use crate::report::{FrameSource, RenderReport};
use crate::time::Seconds;

use super::{CheckOutcome, Ctx, failed, passed};

/// A maximal run of adjacent spans with one identity — the unit `no_sliver`
/// measures. An overlay cut can split a clip's spans without changing what is
/// on screen, so runs merge on the owning leaf sequence and clip id (or blend
/// id, or black), not on the span or nested window chain. Two sibling nested
/// windows of the same child clip merge as one continuous picture, while a
/// root and child clip sharing an id stay distinct sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunId {
    Clip { sequence: u32, id: u32 },
    Blend { sequence: u32, id: u32 },
    Text { sequence: u32, id: u32 },
    Black,
}

#[derive(Debug, Clone)]
pub(super) struct Run {
    pub(super) id: RunId,
    /// The topmost clip's asset, for [`Expectation::NoSliver`]'s filter.
    asset: Option<u32>,
    start: i64,
    frames: i64,
    timeline_end: Seconds,
}

pub(super) fn runs(report: &RenderReport) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for span in &report.frame_map {
        let sequence = span
            .origin
            .as_ref()
            .map_or(report.sequence, |origin| origin.sequence);
        let (id, asset) = match &span.source {
            FrameSource::Clip { clip, asset, .. } => (
                RunId::Clip {
                    sequence,
                    id: *clip,
                },
                Some(*asset),
            ),
            FrameSource::Blend { id, .. } => (RunId::Blend { sequence, id: *id }, None),
            FrameSource::Text { id } => (RunId::Text { sequence, id: *id }, None),
            FrameSource::Black => (RunId::Black, None),
        };
        if let Some(last) = runs.last_mut()
            && last.id == id
            && last.start + last.frames == span.start_frame
            && last.timeline_end == span.timeline_start
        {
            last.frames += span.frames;
            last.timeline_end = span.timeline_end;
            continue;
        }
        runs.push(Run {
            id,
            asset,
            start: span.start_frame,
            frames: span.frames,
            timeline_end: span.timeline_end,
        });
    }
    runs
}

fn describe_run(run: &Run) -> String {
    match &run.id {
        RunId::Clip { id, .. } => match run.asset {
            Some(asset) => format!("clip #{id} (asset #{asset})"),
            None => format!("clip #{id}"),
        },
        RunId::Blend { id, .. } => format!("blend #{id}"),
        RunId::Text { id, .. } => format!("text #{id}"),
        RunId::Black => "black".to_string(),
    }
}

pub(super) fn check_no_sliver(
    ctx: &Ctx<'_>,
    out: CheckOutcome,
    min_frames: i64,
    asset: &Option<u32>,
) -> CheckOutcome {
    for run in runs(ctx.report) {
        if run.start + run.frames <= ctx.f0 || run.start >= ctx.f1 {
            continue;
        }
        if let Some(filter) = asset
            && run.asset != Some(*filter)
        {
            continue;
        }
        if run.frames < min_frames {
            // The merged run is what is measured: clipping it to the anchor
            // would turn a one-frame annotation on a long shot into a "sliver".
            return failed(
                out,
                format!(
                    "{} runs {} frame(s) from f{} (min {min_frames})",
                    describe_run(&run),
                    run.frames,
                    run.start
                ),
            );
        }
    }
    passed(out)
}
