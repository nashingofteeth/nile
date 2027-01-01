//! Trims at or beside a transition: the blend moves, never a gap.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_sub};
use crate::timeline::{
    Clip, MAX_TIMELINE_SECONDS, Segment, Transition, TransitionSource,
    checked_source_span as checked_timeline_span,
};

use super::super::transitions::{ensure_blend_fits, move_blend_edge, transition_only_span};
use super::super::util::{at_least_a_frame, checked_source_span, stamp, track_at};
use super::super::{Batch, EditError, EditOp};
use super::edge::{nothing_at, trim_in_at_on, trim_out_at_on};
use super::finish_trim;
use super::gap::{ripple_gap_in_at, ripple_gap_out_at};
use super::ripple::{trim_in_ripple_at_on, trim_out_ripple_at_on};
use super::target::{TrimRoute, consume_segment, consume_span, edge_span, route_at};

/// The trim keys' routing (`i`/`I`/`o`/`O`): on a gap every case ripples
/// (the gap just shortens and the followers slide left); on a clip,
/// `i`/`o` leave the trimmed material as a gap and `I`/`O` ripple.
///
/// The target is resolved from the raw position first (`target::route_at`),
/// then the edge inside it is snapped; a clip's opposite edge clamps to one
/// frame instead of deleting the clip.
pub fn trim_at_on(
    project: &Project,
    track: usize,
    playhead: f64,
    out: bool,
    ripple: bool,
) -> Result<Batch, EditError> {
    match route_at(project, track, playhead, out)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, ripple)?;
            finish_trim(project, track, batch, removed)
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, out);
            let batch = dispatch_edge(project, track, index, edge, out, ripple)?;
            finish_trim(project, track, batch, removed)
        }
    }
}

/// Apply a resolved edge to whichever segment it landed on.
pub(super) fn dispatch_edge(
    project: &Project,
    track: usize,
    index: usize,
    edge: Seconds,
    out: bool,
    ripple: bool,
) -> Result<Batch, EditError> {
    let segment = track_at(project, track)?.segments[index].clone();
    match segment {
        Segment::Clip(_) => {
            if out {
                if ripple {
                    trim_out_ripple_at_on(project, track, index, edge)
                } else {
                    trim_out_at_on(project, track, index, edge, false)
                }
            } else if ripple {
                trim_in_ripple_at_on(project, track, index, edge)
            } else {
                trim_in_at_on(project, track, index, edge, false)
            }
        }
        // Text and adjustment trims clamp to one visible frame and ripple
        // like a clip.
        Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
            if out {
                if ripple {
                    trim_out_ripple_at_on(project, track, index, edge)
                } else {
                    trim_out_at_on(project, track, index, edge, false)
                }
            } else if ripple {
                trim_in_ripple_at_on(project, track, index, edge)
            } else {
                trim_in_at_on(project, track, index, edge, false)
            }
        }
        // A gap trim is inherently a ripple.
        Segment::Gap(_) => {
            if out {
                ripple_gap_out_at(project, track, &edge)
            } else {
                ripple_gap_in_at(project, track, &edge)
            }
        }
        Segment::Transition(_) => trim_blend_on(project, track, edge, out)?
            .ok_or_else(|| EditError::NothingToTrim(stamp(project, &edge))),
    }
}

/// `i`/`o` with the playhead strictly inside a blend. The transition is part
/// of both neighbours, so its edges are their far ends: `o`/`O` moves the
/// blend's right edge (the preceding clip's out, and the following clip's in),
/// `i`/`I` its left edge. The clip on the moved side covers what the blend
/// gives up, so `a`/`b` stay contiguous and `span / dur` stays 1× — the blend
/// shrinks instead of playing faster. A fade's black side needs no clip
/// neighbour; only a clip side with a missing/stale neighbour refuses
/// `NoClipSide`.
pub(super) fn trim_blend_on(
    project: &Project,
    track: usize,
    t: Seconds,
    out: bool,
) -> Result<Option<Batch>, EditError> {
    let ti = track;
    let tr = track_at(project, ti)?;
    let Some(si) = tr.index_at(t) else {
        return Ok(None);
    };
    let Segment::Transition(trans) = tr.segments[si].clone() else {
        return Ok(None);
    };
    let start = tr.start_of(si);
    let end = checked_add(&start, &trans.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    // At the blend's own far edge there is nothing to trim: the neighbour's
    // effective edge is the blend's *other* end, so `o` at the end and `i` at
    // the start are no-ops (they used to collapse the neighbour into a gap).
    // The other two keys (`i` at the end, `o` at the start) are resolve
    // targets: `target::route_at` consumes the blend.
    if (out && t == end) || (!out && t == start) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    // Strictly inside: at an edge the trim consumes the segment whole.
    if t <= start || t >= end {
        return Ok(None);
    }
    // A clip consumed whole by a fade has no clip segment beside the blend to
    // move the edge against. Refuse clearly instead of blaming its black side.
    // (A normal black side is skipped below; only the borrowed clip side needs
    // a matching neighbour.)
    if transition_only_span(tr, si) {
        return Err(EditError::TransitionOnlySpan);
    }
    // Only a side that is a clip needs its neighbour; a fade's black side
    // needs no clip (it is skipped, not refused). The side still checks that
    // a clip side's neighbour exists and matches its borrowed handle.
    let prev = match si.checked_sub(1).and_then(|i| tr.segments.get(i)) {
        Some(Segment::Clip(c)) => Some(c.clone()),
        _ => None,
    };
    let next = match tr.segments.get(si + 1) {
        Some(Segment::Clip(c)) => Some(c.clone()),
        _ => None,
    };
    let left_dist = checked_sub(&t, &start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let right_dist = checked_sub(&end, &t).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let dur = if out { left_dist } else { right_dist };
    at_least_a_frame(project, &dur)?;

    let (a, b, clip_ops) = if out {
        // The right edge moves left: `a` keeps its start and gives up its far
        // end; the following clip's visible in follows the edge and `b` with
        // it, so the blend keeps `dur` of each side.
        trim_blend_out_sides(
            ti,
            si,
            &trans,
            prev.as_ref(),
            next.as_ref(),
            left_dist,
            right_dist,
        )?
    } else {
        // The left edge moves right: `b` keeps its end; the preceding clip's
        // visible out follows the edge and `a` with it.
        trim_blend_in_sides(
            ti,
            si,
            &trans,
            prev.as_ref(),
            next.as_ref(),
            left_dist,
            right_dist,
        )?
    };
    let blend = EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Transition(trans.clone()),
        after: Segment::Transition(Transition { dur, a, b, ..trans }),
    };
    // Ascending index order, so a Replace pair can't trip an index check.
    let mut ops = clip_ops;
    if out {
        ops.insert(0, blend);
    } else {
        ops.push(blend);
    }
    Ok(Some(Batch {
        ops,
        desc: format!(
            "trim {} through the blend to {}",
            if out { "out" } else { "in" },
            stamp(project, &t)
        ),
        ..Batch::default()
    }))
}

/// The `o`/`O` sides: the right edge moves left, so `a` gives up its far end
/// and the following clip's visible in (and `b`) follow that edge. Returns
/// both sources and the neighbour Replace, whose index is `si + 1`.
fn trim_blend_out_sides(
    ti: usize,
    si: usize,
    trans: &Transition,
    prev: Option<&Clip>,
    next: Option<&Clip>,
    left_dist: Seconds,
    right_dist: Seconds,
) -> Result<(TransitionSource, TransitionSource, Vec<EditOp>), EditError> {
    let mut clip_ops = Vec::new();
    let a = match &trans.a {
        TransitionSource::Black => TransitionSource::Black,
        TransitionSource::Clip {
            asset,
            src_in,
            effects,
            owner,
            ..
        } => {
            let prev = prev.ok_or(EditError::NoClipSide)?;
            let span = checked_source_span(prev, left_dist)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let src_out =
                checked_add(src_in, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            TransitionSource::Clip {
                asset: *asset,
                src_in: *src_in,
                src_out,
                effects: effects.clone(),
                owner: *owner,
            }
        }
    };
    let b = match &trans.b {
        TransitionSource::Black => TransitionSource::Black,
        TransitionSource::Clip {
            asset,
            src_in,
            effects,
            owner,
            ..
        } => {
            let next = next.ok_or(EditError::NoClipSide)?;
            let span = checked_source_span(next, right_dist)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let next_in = checked_sub(&next.asset_in, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            clip_ops.push(EditOp::Replace {
                track: ti,
                index: si + 1,
                before: Segment::Clip(next.clone()),
                after: Segment::Clip(Clip {
                    asset_in: next_in,
                    ..next.clone()
                }),
            });
            TransitionSource::Clip {
                asset: *asset,
                src_in: *src_in,
                src_out: next_in,
                effects: effects.clone(),
                owner: *owner,
            }
        }
    };
    Ok((a, b, clip_ops))
}

/// The `i`/`I` sides: the left edge moves right, so `b` keeps its end and the
/// preceding clip's visible out (and `a`) follow that edge. Returns both
/// sources and the neighbour Replace, whose index is `si - 1`.
fn trim_blend_in_sides(
    ti: usize,
    si: usize,
    trans: &Transition,
    prev: Option<&Clip>,
    next: Option<&Clip>,
    left_dist: Seconds,
    right_dist: Seconds,
) -> Result<(TransitionSource, TransitionSource, Vec<EditOp>), EditError> {
    let mut clip_ops = Vec::new();
    let a = match &trans.a {
        TransitionSource::Black => TransitionSource::Black,
        TransitionSource::Clip {
            asset,
            src_out,
            effects,
            owner,
            ..
        } => {
            let prev = prev.ok_or(EditError::NoClipSide)?;
            let span = checked_source_span(prev, left_dist)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let prev_out = checked_add(&prev.asset_out, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            clip_ops.push(EditOp::Replace {
                track: ti,
                index: si - 1,
                before: Segment::Clip(prev.clone()),
                after: Segment::Clip(Clip {
                    asset_out: prev_out,
                    ..prev.clone()
                }),
            });
            TransitionSource::Clip {
                asset: *asset,
                src_in: prev_out,
                src_out: *src_out,
                effects: effects.clone(),
                owner: *owner,
            }
        }
    };
    let b = match &trans.b {
        TransitionSource::Black => TransitionSource::Black,
        TransitionSource::Clip {
            asset,
            src_out,
            effects,
            owner,
            ..
        } => {
            let next = next.ok_or(EditError::NoClipSide)?;
            let span = checked_source_span(next, right_dist)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let src_in =
                checked_sub(src_out, &span).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            TransitionSource::Clip {
                asset: *asset,
                src_in,
                src_out: *src_out,
                effects: effects.clone(),
                owner: *owner,
            }
        }
    };
    Ok((a, b, clip_ops))
}

/// The blend's side on a ripple-trimmed neighbour: it follows the clip's new
/// edge while keeping its own rate (`span / dur`). `None` when the side is
/// black; an overflowing rate or span is refused.
fn tracked_ripple_side(
    blend: &Transition,
    side: &TransitionSource,
    out: bool,
    after: &Clip,
) -> Result<Option<TransitionSource>, EditError> {
    let TransitionSource::Clip {
        asset,
        effects,
        owner,
        ..
    } = side
    else {
        return Ok(None);
    };
    let rate = side
        .checked_rate(blend.dur)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let span =
        checked_timeline_span(blend.dur, rate).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let tracked = if out {
        TransitionSource::Clip {
            asset: *asset,
            src_in: after.asset_out,
            src_out: checked_add(&after.asset_out, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            effects: effects.clone(),
            owner: *owner,
        }
    } else {
        TransitionSource::Clip {
            asset: *asset,
            src_in: checked_sub(&after.asset_in, &span)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            src_out: after.asset_in,
            effects: effects.clone(),
            owner: *owner,
        }
    };
    Ok(Some(tracked))
}

/// A trim on a clip that borders a blend on the trimmed side (`out` = the
/// clip's tail, `in` = its head). The blend is part of the clip, so its side
/// on that neighbour follows the new edge instead of a gap opening:
///
/// - `i`/`o` (not ripple) grow the blend over the trimmed span — the timeline
///   keeps its length and the material moves into the transition;
/// - `I`/`O` (ripple) keep the blend's `dur` and let the sequence slide: the
///   side follows the edge, and because the clip got shorter the blend and
///   every follower shift for free (a track is a sequence).
///
/// Either way `span / dur` stays the neighbour's rate and the side stays
/// contiguous with the clip. `None` when there is no blend on that side.
pub(super) fn trim_beside_blend_on(
    project: &Project,
    track: usize,
    si: usize,
    t: Seconds,
    out: bool,
    ripple: bool,
) -> Result<Option<Batch>, EditError> {
    let tr = track_at(project, track)?;
    let Segment::Clip(c) = &tr.segments[si] else {
        return Ok(None);
    };
    let bi = if out {
        let Some(bi) = (si + 1 < tr.segments.len()).then_some(si + 1) else {
            return Ok(None);
        };
        bi
    } else {
        let Some(bi) = si.checked_sub(1) else {
            return Ok(None);
        };
        bi
    };
    let Segment::Transition(blend) = &tr.segments[bi] else {
        return Ok(None);
    };
    // A full-fade span that consumed another clip is not this live clip's
    // blend; trimming this clip leaves a gap beside the owned span instead of
    // mutating its duration or side span.
    if transition_only_span(tr, bi) {
        return Ok(None);
    }
    let seg_start = tr.start_of(si);
    let delta = if out {
        let end = checked_add(&seg_start, &c.duration())
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        checked_sub(&end, &t).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
    } else {
        checked_sub(&t, &seg_start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
    };
    if delta <= Seconds::from_integer(0) {
        return Ok(None);
    }
    let mut after = if out {
        let spanned = checked_source_span(c, t - seg_start)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        Clip {
            asset_out: checked_add(&c.asset_in, &spanned)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            ..c.clone()
        }
    } else {
        let spanned =
            checked_source_span(c, delta).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        Clip {
            asset_in: checked_add(&c.asset_in, &spanned)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
            ..c.clone()
        }
    };
    if !out {
        after.rebase_crop_keys(delta)?;
    }
    at_least_a_frame(project, &after.duration())?;

    let bstart = tr.start_of(bi);
    let next = if ripple {
        // The side on the trimmed neighbour follows its new edge; the blend's
        // `dur` and its other side stay put, so the rate is unchanged.
        let side = if out { &blend.a } else { &blend.b };
        let Some(tracked) = tracked_ripple_side(blend, side, out, &after)? else {
            return Ok(None);
        };
        if out {
            Transition {
                a: tracked,
                ..blend.clone()
            }
        } else {
            Transition {
                b: tracked,
                ..blend.clone()
            }
        }
    } else if out {
        let bend =
            checked_add(&bstart, &blend.dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        move_blend_edge(blend, bstart, t, bend, true)?
    } else {
        move_blend_edge(blend, bstart, bstart, t, false)?
    };
    ensure_blend_fits(project, &next)?;
    let clip_op = EditOp::Replace {
        track,
        index: si,
        before: Segment::Clip(c.clone()),
        after: Segment::Clip(after),
    };
    let blend_op = EditOp::Replace {
        track,
        index: bi,
        before: Segment::Transition(blend.clone()),
        after: Segment::Transition(next),
    };
    let ops = if out {
        vec![clip_op, blend_op]
    } else {
        vec![blend_op, clip_op]
    };
    Ok(Some(Batch {
        ops,
        desc: format!(
            "trim {} to {}",
            if out { "out" } else { "in" },
            stamp(project, &t)
        ),
        ..Batch::default()
    }))
}
