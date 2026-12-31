//! Maximal runs of one picture identity, and the checks that measure them.

use crate::project::Sequence;
use crate::report::{FrameSource, RenderReport};
use crate::time::Seconds;
use crate::timeline::{Clip, Segment};

use super::{CheckOutcome, Ctx, failed, passed};

/// A maximal run of adjacent spans with one identity — the unit `no_sliver`
/// measures. An overlay cut can split a clip's spans without changing what is
/// on screen, so runs merge on the clip id (or blend id, or black), not on the
/// span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunId {
    Clip(u32),
    Blend(u32),
    Text(u32),
    Black,
}

#[derive(Debug, Clone)]
pub(super) struct Run {
    pub(super) id: RunId,
    /// The topmost clip's asset, for [`Expectation::NoSliver`]'s filter.
    asset: Option<u32>,
    start: i64,
    frames: i64,
    timeline_start: Seconds,
    timeline_end: Seconds,
}

impl Run {
    pub(super) fn overlaps_timeline(&self, span: (Seconds, Seconds)) -> bool {
        self.timeline_start < span.1 && self.timeline_end > span.0
    }
}

pub(super) fn runs(report: &RenderReport) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for span in &report.frame_map {
        let (id, asset) = match &span.source {
            FrameSource::Clip { clip, asset, .. } => (RunId::Clip(*clip), Some(*asset)),
            FrameSource::Blend { id, .. } => (RunId::Blend(*id), None),
            FrameSource::Text { id } => (RunId::Text(*id), None),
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
            timeline_start: span.timeline_start,
            timeline_end: span.timeline_end,
        });
    }
    runs
}

fn describe_run(run: &Run) -> String {
    match run.id {
        RunId::Clip(id) => match run.asset {
            Some(asset) => format!("clip #{id} (asset #{asset})"),
            None => format!("clip #{id}"),
        },
        RunId::Blend(id) => format!("blend #{id}"),
        RunId::Text(id) => format!("text #{id}"),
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

/// The clip with `id` in `sequence`, its track index and timeline start, for
/// the checks that need the project's effects and adjustment tracks.
pub(super) fn clip_on(sequence: &Sequence, id: u32) -> Option<(usize, &Clip, Seconds)> {
    for (track_index, track) in sequence.timeline.tracks.iter().enumerate() {
        for (index, segment) in track.segments.iter().enumerate() {
            if let Segment::Clip(clip) = segment
                && clip.id == id
            {
                return Some((track_index, clip, track.start_of(index)));
            }
        }
    }
    None
}

/// The clip with `id` in `sequence` and its timeline start, for the checks
/// that need the project's effects.
pub(super) fn clip_start(sequence: &Sequence, id: u32) -> Option<(&Clip, Seconds)> {
    clip_on(sequence, id).map(|(_, clip, start)| (clip, start))
}

/// The part of `run` that overlaps the anchor, in clip-relative seconds. A
/// point anchor yields a degenerate window (`from == to`); the caller decides
/// whether a point is meaningful for it.
pub(super) fn run_window(
    run: &Run,
    span: (Seconds, Seconds),
    clip_start: Seconds,
) -> Option<(Seconds, Seconds)> {
    let from = run.timeline_start.max(span.0) - clip_start;
    let to = run.timeline_end.min(span.1) - clip_start;
    (to >= from).then_some((from, to))
}
