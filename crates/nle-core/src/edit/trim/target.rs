//! Which segment a trim addresses, resolved before the frame snap.
//!
//! `--at 1.99` beside a cut at 2.0 snaps to 2.0 (30 fps) and used to address
//! the *next* clip; `trim-out` then deleted it. Targeting now reads the raw
//! position, and only the edge inside that segment is snapped/clamped, so
//! rounding can never cross a cut.
//!
//! A trim never deletes a clip: at the clip's opposite edge the edge clamps to
//! one visible frame (source span = one frame × speed), leaving a gap or
//! rippling as the caller asked. Gaps and transitions keep the consume rule —
//! they are not clips. A blend's outer edge is a no-op for the neighbour on
//! the far side (`blend_ends_at`/`blend_starts_at`).

use crate::project::Project;
use crate::time::{Seconds, checked_frames_to_seconds};
use crate::timeline::{Segment, Track};

use super::super::clip::{delete_range_on, delete_segment_on};
use super::super::transitions::{blend_ends_at, blend_starts_at};
use super::super::util::{exact_time, raw_index_at, snap, stamp, track_at};
use super::super::{Batch, EditError, RemovedSpan};
use super::blend::dispatch_edge;
use super::finish_trim;

/// Where the trim edge lands once its segment is known.
pub(super) enum TrimRoute {
    /// Move `index`'s edge to `edge`: a frame boundary clamped to stay inside
    /// the segment (a clip keeps at least one visible frame).
    Edge { index: usize, edge: Seconds },
    /// The raw position is a gap's or transition's own edge, so it is
    /// consumed whole (a clip clamps to one frame instead).
    Consume(usize),
    /// A blend owns the neighbour's edge here: nothing to trim.
    Nothing,
}

/// Resolve a positional trim (`--at`, the keys' playhead).
pub(super) fn route_at(
    project: &Project,
    track: usize,
    at: f64,
    out: bool,
) -> Result<TrimRoute, EditError> {
    let tr = track_at(project, track)?;
    let raw = exact_time(at)?;
    let Some(index) = raw_index_at(tr, at, out)? else {
        // Nothing on this side is a real edge only at the end of a non-empty
        // track (`i` at 0, `o` at the end). An empty track or a position
        // outside it has no segment at all, and must say so.
        if tr.segments.is_empty() || raw < Seconds::from_integer(0) || raw > tr.end() {
            return Err(EditError::NoSegment);
        }
        return Ok(TrimRoute::Nothing);
    };
    route_on(project, tr, index, at, out)
}

/// Consume the segment/route at `index`: a whole adjacent-gap region reads as
/// one gap, so consuming any of its edges removes the full run, not one
/// fragment. Other segments keep the single-segment delete rule.
pub(super) fn consume_segment(
    project: &Project,
    track: usize,
    index: usize,
    ripple: bool,
) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    if matches!(tr.segments.get(index), Some(Segment::Gap(_))) {
        let mut first = index;
        while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
            first -= 1;
        }
        let mut last = index;
        while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
            last += 1;
        }
        if first != last {
            return delete_range_on(project, track, first, last, true);
        }
    }
    delete_segment_on(project, track, index, ripple)
}

/// Resolve and apply a trim addressed by a stable index (`--clip N` /
/// `--seg N`). The new edge must lie within that segment; the segment keeps
/// its edge rule (a clip clamps, a gap/transition is removed).
pub fn trim_segment_on(
    project: &Project,
    track: usize,
    index: usize,
    at: f64,
    out: bool,
    ripple: bool,
) -> Result<Batch, EditError> {
    match route_segment(project, track, index, at, out)? {
        TrimRoute::Nothing => Err(super::edge::nothing_at(project, at)),
        // A named target is stable only while the segment exists. Removing a
        // gap/transition here would shift every following `--seg` index, so
        // the explicit form leaves removal to `delete`.
        TrimRoute::Consume(index) => {
            let segment = &track_at(project, track)?.segments[index];
            Err(EditError::TrimWouldConsume {
                target: segment_note(segment),
            })
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, out);
            let batch = dispatch_edge(project, track, index, edge, out, ripple)?;
            finish_trim(project, track, batch, removed)
        }
    }
}

/// The adjacent gap run `[first..=last]` around `index` and its timeline
/// bounds, mirroring `consume_segment`'s region reading.
fn gap_region_bounds(tr: &Track, index: usize) -> (Seconds, Seconds) {
    let mut first = index;
    while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
        first -= 1;
    }
    let mut last = index;
    while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
        last += 1;
    }
    (
        tr.start_of(first),
        tr.start_of(last) + tr.segments[last].duration(),
    )
}

/// The timeline span an edge trim addresses on `track`: the head from the
/// segment/region start to the edge for `in`, or the tail from the edge to
/// its end for `out`. Computed from the pre-edit addressed geometry.
pub(super) fn edge_span(
    project: &Project,
    track: usize,
    index: usize,
    edge: Seconds,
    out: bool,
) -> Option<RemovedSpan> {
    let tr = track_at(project, track).ok()?;
    let segment = tr.segments.get(index)?;
    let (start, end) = if matches!(segment, Segment::Gap(_)) {
        gap_region_bounds(tr, index)
    } else {
        let start = tr.start_of(index);
        (start, start + segment.duration())
    };
    let (lo, hi) = if out { (edge, end) } else { (start, edge) };
    (lo < hi).then(|| RemovedSpan::new(lo, hi))
}

/// The timeline span a whole-segment trim consume addresses: for a gap the
/// whole adjacent gap region plus any boundary transitions the delete swallows
/// (the same range `consume_segment` deletes, with blends that restore a
/// handle excluded); for a transition its own span.
pub(super) fn consume_span(project: &Project, track: usize, index: usize) -> Option<RemovedSpan> {
    let tr = track_at(project, track).ok()?;
    let segment = tr.segments.get(index)?;
    if matches!(segment, Segment::Gap(_)) {
        let mut first = index;
        while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
            first -= 1;
        }
        let mut last = index;
        while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
            last += 1;
        }
        return crate::edit::removed_range_span(project, track, first, last)
            .ok()
            .flatten();
    }
    let start = tr.start_of(index);
    let end = start + segment.duration();
    (start < end).then(|| RemovedSpan::new(start, end))
}

fn route_segment(
    project: &Project,
    track: usize,
    index: usize,
    at: f64,
    out: bool,
) -> Result<TrimRoute, EditError> {
    let tr = track_at(project, track)?;
    let segment = tr
        .segments
        .get(index)
        .ok_or(EditError::SegmentNotFound(index))?;
    let start = tr.start_of(index);
    let end = start + segment.duration();
    let raw = exact_time(at)?;
    if raw < start || raw > end {
        return Err(EditError::TrimEdgeOutside {
            at: stamp(project, &raw),
            target: segment_note(segment),
        });
    }
    // The addressed segment's own edge is already there: a no-op (and the
    // repeat-trim case after a successful trim), not a consume of its
    // opposite side.
    if raw == if out { end } else { start } {
        return Ok(TrimRoute::Nothing);
    }
    // Adjacent gaps read as one region for an unnamed trim, but trimming the
    // region collapses its fragments and would shift the named segment's
    // index; the named form refuses instead (like consuming any other
    // segment).
    if matches!(segment, Segment::Gap(_)) {
        let mut first = index;
        while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
            first -= 1;
        }
        let mut last = index;
        while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
            last += 1;
        }
        if first != last {
            return Err(EditError::TrimWouldConsume {
                target: segment_note(segment),
            });
        }
    }
    route_on(project, tr, index, at, out)
}

fn route_on(
    project: &Project,
    tr: &Track,
    index: usize,
    at: f64,
    out: bool,
) -> Result<TrimRoute, EditError> {
    let segment = &tr.segments[index];
    let raw = exact_time(at)?;
    if matches!(segment, Segment::Gap(_)) {
        // Adjacent gaps are one region: only the region's outer edge is
        // consumed; an internal boundary trims the region like an interior
        // playhead instead of deleting just one fragment.
        let mut first = index;
        while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
            first -= 1;
        }
        let mut last = index;
        while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
            last += 1;
        }
        let region_start = tr.start_of(first);
        let region_end = tr.start_of(last) + tr.segments[last].duration();
        if (out && raw == region_start) || (!out && raw == region_end) {
            return Ok(TrimRoute::Consume(index));
        }
        return Ok(match clamp_inside(project, region_start, region_end, at) {
            Some(edge) => TrimRoute::Edge { index, edge },
            None => TrimRoute::Nothing,
        });
    }
    let start = tr.start_of(index);
    let end = start + segment.duration();
    let far = if out { raw == start } else { raw == end };
    if far {
        return Ok(match segment {
            Segment::Clip(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
                // A blend's outer edge is not the clip's edge: trimming there
                // is a no-op, not a one-frame clip.
                let blend = if out {
                    blend_ends_at(tr, raw)
                } else {
                    blend_starts_at(tr, raw)
                };
                if blend {
                    return Ok(TrimRoute::Nothing);
                }
                match one_frame_edge(project, start, end, out) {
                    Some(edge) => TrimRoute::Edge { index, edge },
                    // A one-frame clip is already as short as a trim allows.
                    None => TrimRoute::Nothing,
                }
            }
            // Transitions keep the consume rule: they are not clips.
            Segment::Transition(_) => TrimRoute::Consume(index),
            Segment::Gap(_) => unreachable!("gaps handled above"),
        });
    }
    match clamp_inside(project, start, end, at) {
        Some(edge) => Ok(TrimRoute::Edge { index, edge }),
        // Below two frames there is no interior frame to move the edge to.
        None => Ok(TrimRoute::Nothing),
    }
}

/// The nearest frame boundary to `at`, clamped to `[start + frame, end - frame]`
/// so the segment keeps at least one visible frame on both sides.
fn clamp_inside(project: &Project, start: Seconds, end: Seconds, at: f64) -> Option<Seconds> {
    let frame = frame(project)?;
    let lo = start + frame;
    let hi = end - frame;
    if lo > hi {
        return None;
    }
    let snapped = snap(project, at).ok()?;
    Some(snapped.max(lo).min(hi))
}

/// The edge one visible frame in from the addressed side: the shortest span a
/// trim may leave (source span = one frame × the clip's speed downstream).
fn one_frame_edge(project: &Project, start: Seconds, end: Seconds, out: bool) -> Option<Seconds> {
    let frame = frame(project)?;
    if start + frame >= end {
        return None;
    }
    Some(if out { start + frame } else { end - frame })
}

fn frame(project: &Project) -> Option<Seconds> {
    match project.fps {
        // Without a rate the model's grid is whole seconds (`snap`), so use
        // the same unit as its "one frame".
        None => Some(Seconds::from_integer(1)),
        Some(fps) => checked_frames_to_seconds(1, fps),
    }
}

/// Describe the addressed segment for the edge-outside refusal.
fn segment_note(segment: &Segment) -> String {
    match segment {
        Segment::Clip(c) => format!("clip #{}", c.id),
        Segment::Gap(_) => "the gap".to_string(),
        Segment::Transition(t) => format!("transition #{}", t.id),
        Segment::Text(t) => format!("text #{}", t.id),
        Segment::Adjustment(a) => format!("adjustment #{}", a.id),
        Segment::Sequence(n) => format!("nested sequence #{}", n.id),
    }
}
