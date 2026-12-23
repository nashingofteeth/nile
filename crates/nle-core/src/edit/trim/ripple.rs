//! `I`/`O`: ripple trims on clips skip leftover-gap ops; on gaps they shrink
//! the region and slide followers.
//!
//! Targeting is the shared raw-position resolution (`target::route_at`), so a
//! cut that the frame snap crosses no longer selects the next neighbour.

use crate::project::Project;
use crate::time::Seconds;

use super::super::util::{coalesce_gaps_in_batch, video_track_index};
use super::super::{Batch, EditError};
use super::edge::{nothing_at, trim_in_at_on, trim_out_at_on};
use super::finish_trim;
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
/// followers slide left (no gap is left behind). On a gap, shrink the gap
/// region and slide followers, matching `trim_at_on(..., ripple=true)`.
pub fn trim_in_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    match route_at(project, track, playhead, false)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, true)?;
            finish_trim(project, track, batch, removed)
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, false);
            let batch = trim_in_ripple_at_on(project, track, index, edge)?;
            finish_trim(project, track, batch, removed)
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
    let batch = trim_in_at_on(project, track, si, t, true)?;
    coalesce_gaps_in_batch(project, track, batch)
}

/// `O` — ripple trim-out: the clip's tail is cut at the playhead and the
/// followers slide left (no gap left behind). On a gap, shrink the gap
/// region and slide followers, matching `trim_at_on(..., ripple=true)`.
pub fn trim_out_ripple_on(
    project: &Project,
    track: usize,
    playhead: f64,
) -> Result<Batch, EditError> {
    match route_at(project, track, playhead, true)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, true)?;
            finish_trim(project, track, batch, removed)
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, true);
            let batch = trim_out_ripple_at_on(project, track, index, edge)?;
            finish_trim(project, track, batch, removed)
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
    let batch = trim_out_at_on(project, track, si, t, true)?;
    coalesce_gaps_in_batch(project, track, batch)
}
