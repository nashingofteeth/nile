//! `I`/`O`: ripple trims, which drop the leftover-gap ops on a clip.
//!
//! Targeting is the shared raw-position resolution (`target::route_at`), so a
//! cut that the frame snap crosses no longer selects the next neighbour.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::Segment;

use super::super::util::{track_at, video_track_index};
use super::super::{Batch, EditError, EditOp};
use super::TrimPlan;
use super::blend::trim_beside_blend_on;
use super::edge::{nothing_at, trim_in_at_on, trim_out_at_on};
use super::target::{TrimRoute, consume_segment, consume_span, edge_span, route_at};

/// `I` — ripple trim of the in-point: followers slide left by the amount
/// trimmed.
pub fn trim_in_ripple(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_in_ripple_on(project, video_track_index(project)?, playhead)
}

/// `O` — ripple trim of the out-point: followers slide left by the amount
/// trimmed.
pub fn trim_out_ripple(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_out_ripple_on(project, video_track_index(project)?, playhead)
}

/// `I` — ripple trim-in: the clip's head is cut at the playhead and the
/// followers slide left (no gap is left behind). On a gap, identical to
/// `i` (gap trims are inherently ripple).
pub fn trim_in_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    trim_in_ripple_on_plan(project, track, playhead).map(|plan| plan.batch)
}

/// [`trim_in_ripple_on`] carrying the timeline span the trim addresses.
pub fn trim_in_ripple_on_plan(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<TrimPlan, EditError> {
    match route_at(project, track, playhead, false)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, true)?;
            Ok(TrimPlan { batch, removed })
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, false);
            let batch = trim_in_ripple_at_on(project, track, index, edge)?;
            Ok(TrimPlan { batch, removed })
        }
    }
}

/// The resolved form: `si` is known and `t` lies inside it.
pub(super) fn trim_in_ripple_at_on(
    project: &Project,
    track: usize,
    si: usize,
    t: Seconds,
) -> Result<Batch, EditError> {
    let on_clip = matches!(
        track_at(project, track)?.segments[si],
        Segment::Clip(_) | Segment::Text(_)
    );
    // Ripple strips the leftover-gap ops, but only when the playhead is
    // on a clip/text (gap-region trims are inherently ripple and keep theirs).
    if on_clip && let Some(batch) = trim_beside_blend_on(project, track, si, t, false, true)? {
        return Ok(batch);
    }
    let mut batch = trim_in_at_on(project, track, si, t)?;
    if on_clip {
        batch.ops.retain(|op| {
            !matches!(
                op,
                EditOp::Insert {
                    segment: Segment::Gap(_),
                    ..
                } | EditOp::Replace {
                    before: Segment::Gap(_),
                    ..
                }
            )
        });
    }
    Ok(batch)
}

/// `O` — ripple trim-out: the clip's tail is cut at the playhead and the
/// followers slide left (no gap left behind). On a gap, identical to `o`.
pub fn trim_out_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    trim_out_ripple_on_plan(project, track, playhead).map(|plan| plan.batch)
}

/// [`trim_out_ripple_on`] carrying the timeline span the trim addresses.
pub fn trim_out_ripple_on_plan(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<TrimPlan, EditError> {
    match route_at(project, track, playhead, true)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, true)?;
            Ok(TrimPlan { batch, removed })
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, true);
            let batch = trim_out_ripple_at_on(project, track, index, edge)?;
            Ok(TrimPlan { batch, removed })
        }
    }
}

/// The resolved form: `si` is known and `t` lies inside it.
pub(super) fn trim_out_ripple_at_on(
    project: &Project,
    track: usize,
    si: usize,
    t: Seconds,
) -> Result<Batch, EditError> {
    let on_clip = matches!(
        track_at(project, track)?.segments[si],
        Segment::Clip(_) | Segment::Text(_)
    );
    if on_clip && let Some(batch) = trim_beside_blend_on(project, track, si, t, true, true)? {
        return Ok(batch);
    }
    let mut batch = trim_out_at_on(project, track, si, t)?;
    if on_clip {
        batch.ops.retain(|op| {
            !matches!(
                op,
                EditOp::Insert {
                    segment: Segment::Gap(_),
                    ..
                } | EditOp::Replace {
                    before: Segment::Gap(_),
                    ..
                }
            )
        });
    }
    Ok(batch)
}
