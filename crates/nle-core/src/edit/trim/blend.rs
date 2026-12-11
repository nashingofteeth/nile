//! Trims at or beside a transition: the blend moves, never a gap.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Clip, Segment, Transition, TransitionSource};

use super::super::clip::{delete_segment_on, trim_consume_target_on};
use super::super::transitions::{ensure_blend_fits, move_blend_edge};
use super::super::util::{at_least_a_frame, snap, source_span, stamp, track_at};
use super::super::{Batch, EditError, EditOp};
use super::edge::{trim_in_on, trim_out_on};
use super::gap::{is_gap_at_on, ripple_gap_in_on, ripple_gap_out_on};
use super::ripple::{trim_in_ripple_on, trim_out_ripple_on};

/// The trim keys' routing (`i`/`I`/`o`/`O`): on a gap every case ripples
/// (the gap just shortens and the followers slide left); on a clip,
/// `i`/`o` leave the trimmed material as a gap and `I`/`O` ripple. At a
/// segment's edge the trim would consume it whole, so delete it instead —
/// `o`/`O` at a segment's start, `i`/`I` at its end.
pub fn trim_at_on(
    project: &Project,
    track: usize,
    playhead: f64,
    out: bool,
    ripple: bool,
) -> Result<Batch, EditError> {
    if let Some(si) = trim_consume_target_on(project, track, playhead, out) {
        return delete_segment_on(project, track, si, ripple);
    }
    // Inside a blend the trim addresses the neighbour the transition is part
    // of (`o`/`O` the preceding clip, `i`/`I` the following one), not the
    // blend itself.
    if let Some(batch) = trim_blend_on(project, track, playhead, out)? {
        return Ok(batch);
    }
    if is_gap_at_on(project, track, playhead) {
        if out {
            ripple_gap_out_on(project, track, playhead)
        } else {
            ripple_gap_in_on(project, track, playhead)
        }
    } else if out {
        if ripple {
            trim_out_ripple_on(project, track, playhead)
        } else {
            trim_out_on(project, track, playhead)
        }
    } else if ripple {
        trim_in_ripple_on(project, track, playhead)
    } else {
        trim_in_on(project, track, playhead)
    }
}

/// `i`/`o` with the playhead strictly inside a blend. The transition is part
/// of both neighbours, so its edges are their far ends: `o`/`O` moves the
/// blend's right edge (the preceding clip's out, and the following clip's in),
/// `i`/`I` its left edge. The clip on the moved side covers what the blend
/// gives up, so `a`/`b` stay contiguous and `span / dur` stays 1× — the blend
/// shrinks instead of playing faster. A fade's black side has no clip, so it
/// is refused rather than guessed at.
pub(super) fn trim_blend_on(
    project: &Project,
    track: usize,
    playhead: f64,
    out: bool,
) -> Result<Option<Batch>, EditError> {
    let t = snap(project, playhead)?;
    let ti = track;
    let tr = track_at(project, ti)?;
    let Some(si) = tr.index_at(t) else {
        return Ok(None);
    };
    let Segment::Transition(trans) = tr.segments[si].clone() else {
        return Ok(None);
    };
    let start = tr.start_of(si);
    let end = start + trans.dur;
    // At the blend's own far edge there is nothing to trim: the neighbour's
    // effective edge is the blend's *other* end, so `o` at the end and `i` at
    // the start are no-ops (they used to collapse the neighbour into a gap).
    // The other two keys (`i` at the end, `o` at the start) are resolve
    // targets: `trim_consume_target_on` runs first and deletes the blend.
    if (out && t == end) || (!out && t == start) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    // Strictly inside: at an edge the trim consumes the segment whole.
    if t <= start || t >= end {
        return Ok(None);
    }
    let (Some(Segment::Clip(prev)), Some(Segment::Clip(next))) = (
        si.checked_sub(1).and_then(|i| tr.segments.get(i)),
        tr.segments.get(si + 1),
    ) else {
        return Err(EditError::NoClipSide);
    };
    let (prev, next) = (prev.clone(), next.clone());
    let (
        TransitionSource::Clip {
            src_in: a_in,
            src_out: a_out,
            ..
        },
        TransitionSource::Clip {
            src_in: b_in,
            src_out: b_out,
            ..
        },
    ) = (&trans.a, &trans.b)
    else {
        return Err(EditError::NoClipSide);
    };
    let a_asset = trans.a.asset().ok_or(EditError::NoClipSide)?;
    let b_asset = trans.b.asset().ok_or(EditError::NoClipSide)?;
    let dur = if out { t - start } else { end - t };
    at_least_a_frame(project, &dur)?;

    let (a, b, clip_op) = if out {
        // The right edge moves left: `a` keeps its start and gives up its far
        // end; the following clip's visible in follows the edge and `b` with
        // it, so the blend keeps `dur` of each side.
        let next_in = next.asset_in - source_span(&next, end - t);
        (
            TransitionSource::Clip {
                asset: a_asset,
                src_in: *a_in,
                src_out: *a_in + source_span(&prev, dur),
                effects: prev.effects.clone(),
            },
            TransitionSource::Clip {
                asset: b_asset,
                src_in: *b_in,
                src_out: next_in,
                effects: next.effects.clone(),
            },
            EditOp::Replace {
                track: ti,
                index: si + 1,
                before: Segment::Clip(next.clone()),
                after: Segment::Clip(Clip {
                    asset_in: next_in,
                    ..next.clone()
                }),
            },
        )
    } else {
        // The left edge moves right: `b` keeps its end; the preceding clip's
        // visible out follows the edge and `a` with it.
        let prev_out = prev.asset_out + source_span(&prev, t - start);
        (
            TransitionSource::Clip {
                asset: a_asset,
                src_in: prev_out,
                src_out: *a_out,
                effects: prev.effects.clone(),
            },
            TransitionSource::Clip {
                asset: b_asset,
                src_in: *b_out - source_span(&next, dur),
                src_out: *b_out,
                effects: next.effects.clone(),
            },
            EditOp::Replace {
                track: ti,
                index: si - 1,
                before: Segment::Clip(prev.clone()),
                after: Segment::Clip(Clip {
                    asset_out: prev_out,
                    ..prev.clone()
                }),
            },
        )
    };
    let blend = EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Transition(trans.clone()),
        after: Segment::Transition(Transition { dur, a, b, ..trans }),
    };
    // Ascending index order, so a Replace pair can't trip an index check.
    let ops = if out {
        vec![blend, clip_op]
    } else {
        vec![clip_op, blend]
    };
    Ok(Some(Batch {
        ops,
        desc: format!(
            "trim {} through the blend to {}",
            if out { "out" } else { "in" },
            stamp(project, &t)
        ),
    }))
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
    let seg_start = tr.start_of(si);
    let delta = if out {
        seg_start + c.duration() - t
    } else {
        t - seg_start
    };
    if delta <= Seconds::from_integer(0) {
        return Ok(None);
    }
    let mut after = if out {
        Clip {
            asset_out: c.asset_in + source_span(c, t - seg_start),
            ..c.clone()
        }
    } else {
        Clip {
            asset_in: c.asset_in + source_span(c, delta),
            ..c.clone()
        }
    };
    if !out {
        after.rebase_crop_keys(delta);
    }
    at_least_a_frame(project, &after.duration())?;

    let bstart = tr.start_of(bi);
    let next = if ripple {
        // The side on the trimmed neighbour follows its new edge; the blend's
        // `dur` and its other side stay put, so the rate is unchanged.
        let side = if out { &blend.a } else { &blend.b };
        let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            effects,
        } = side
        else {
            return Ok(None);
        };
        let rate = (*src_out - *src_in) / blend.dur;
        let tracked = if out {
            TransitionSource::Clip {
                asset: *asset,
                src_in: after.asset_out,
                src_out: after.asset_out + blend.dur * rate,
                effects: effects.clone(),
            }
        } else {
            TransitionSource::Clip {
                asset: *asset,
                src_in: after.asset_in - blend.dur * rate,
                src_out: after.asset_in,
                effects: effects.clone(),
            }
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
        move_blend_edge(blend, bstart, t, bstart + blend.dur, true)
    } else {
        move_blend_edge(blend, bstart, bstart, t, false)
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
    }))
}
