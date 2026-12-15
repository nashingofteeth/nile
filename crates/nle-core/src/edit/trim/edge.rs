//! Clip-edge trims: `i`/`o`, including the gap-region arm.
//!
//! Targeting is resolved from the raw position (`target::route_at`), then the
//! edge inside that segment is snapped and clamped; see `target.rs`.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, Segment};

use super::super::util::{
    at_least_a_frame, coalesce_gaps_in_batch, exact_time, gap_piece, gap_region_at, source_span,
    stamp, track_at, video_track_index,
};
use super::super::{Batch, EditError, EditOp};
use super::blend::trim_beside_blend_on;
use super::gap::shrink_gap_region;
use super::target::{TrimRoute, consume_segment, route_at};

/// `i` — trim the in-point of the clip ending at the playhead on the first
/// video track, leaving the trimmed material as a gap.
pub fn trim_in(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_in_on(project, video_track_index(project)?, playhead)
}

/// `o` — trim the out-point of the clip starting at the playhead on the first
/// video track, leaving the trimmed material as a gap.
pub fn trim_out(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_out_on(project, video_track_index(project)?, playhead)
}

/// `i` — trim the in-edge of whatever is under the playhead:
/// - clip: its head is cut at the playhead and a gap of the trimmed
///   material takes its place (everything else stays put);
/// - gap: the previous clip's tail extends into it (material permitting);
///   a leading gap shortens from the front.
pub fn trim_in_on(project: &Project, track: usize, playhead: f64) -> Result<Batch, EditError> {
    match route_at(project, track, playhead, false)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => consume_segment(project, track, index, false),
        TrimRoute::Edge { index, edge } => trim_in_at_on(project, track, index, edge),
    }
}

/// The resolved form: `si` is known and `t` lies inside it.
pub(super) fn trim_in_at_on(
    project: &Project,
    ti: usize,
    si: usize,
    t: Seconds,
) -> Result<Batch, EditError> {
    let track = track_at(project, ti)?;

    if let Segment::Clip(c) = &track.segments[si] {
        let seg_start = track.start_of(si);
        let delta = t - seg_start;
        if delta <= Seconds::from_integer(0) {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        // A blend on the left is part of this clip: the trim moves its right
        // edge instead of leaving a gap.
        if let Some(batch) = trim_beside_blend_on(project, ti, si, t, false, false)? {
            return Ok(batch);
        }
        let mut after = Clip {
            id: c.id,
            asset: c.asset,
            asset_in: c.asset_in + source_span(c, delta),
            asset_out: c.asset_out,
            speed: c.speed,
            effects: c.effects.clone(),
        };
        after.rebase_crop_keys(delta);
        at_least_a_frame(project, &after.duration())?;
        let mut ops = vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Clip(c.clone()),
            after: Segment::Clip(after),
        }];
        // The trimmed head becomes gap: grow the neighboring gap when
        // there is one instead of fragmenting the track with an adjacent
        // second gap.
        if si > 0
            && let Segment::Gap(g) = &track.segments[si - 1]
        {
            ops.push(EditOp::Replace {
                track: ti,
                index: si - 1,
                before: Segment::Gap(g.clone()),
                after: Segment::Gap(Gap {
                    duration: g.duration + delta,
                }),
            });
            let desc = format!("trim in to {}", stamp(project, &t));
            return coalesce_gaps_in_batch(project, ti, Batch { ops, desc });
        }
        if let Some(g) = gap_piece(delta) {
            ops.push(EditOp::Insert {
                track: ti,
                index: si,
                segment: g,
            });
        }
        return Ok(Batch {
            ops,
            desc: format!("trim in to {}", stamp(project, &t)),
        });
    }

    if let Segment::Text(text) = &track.segments[si] {
        let seg_start = track.start_of(si);
        let delta = t - seg_start;
        if delta <= Seconds::from_integer(0) {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        let mut after = text.clone();
        after.duration = text.duration - delta;
        at_least_a_frame(project, &after.duration)?;
        let mut ops = vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Text(text.clone()),
            after: Segment::Text(after),
        }];
        // The trimmed head becomes gap: grow the neighboring gap when there
        // is one instead of fragmenting the track.
        if si > 0
            && let Segment::Gap(g) = &track.segments[si - 1]
        {
            ops.push(EditOp::Replace {
                track: ti,
                index: si - 1,
                before: Segment::Gap(g.clone()),
                after: Segment::Gap(Gap {
                    duration: g.duration + delta,
                }),
            });
            let desc = format!("trim in to {}", stamp(project, &t));
            return coalesce_gaps_in_batch(project, ti, Batch { ops, desc });
        }
        if let Some(g) = gap_piece(delta) {
            ops.push(EditOp::Insert {
                track: ti,
                index: si,
                segment: g,
            });
        }
        return Ok(Batch {
            ops,
            desc: format!("trim in to {}", stamp(project, &t)),
        });
    }

    // Gap region: [first..=last] are Gap segments; the playhead trims the
    // region's in-edge.
    let (ti, first, last, rs, _re) = gap_region_at(project, ti, &t)?;
    let delta = t - rs;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let mut ops = Vec::new();

    // The previous clip's tail extends into the region (if one exists). A
    // transition has no material to stretch in, so the region just shrinks.
    if first > 0
        && let Segment::Clip(prev) = &track.segments[first - 1]
    {
        let pi = first - 1;
        let prev = prev.clone();
        let mut after = prev.clone();
        after.asset_out = prev.asset_out + source_span(&prev, delta);
        let asset = project
            .asset(after.asset)
            .ok_or(EditError::ClipNotFound(after.asset))?;
        if let Some(d) = asset.duration()
            && after.asset_out > d
        {
            return Err(EditError::BeyondAsset {
                id: prev.id,
                out: stamp(project, &after.asset_out),
                duration: stamp(project, &d),
            });
        }
        ops.push(EditOp::Replace {
            track: ti,
            index: pi,
            before: Segment::Clip(prev),
            after: Segment::Clip(after),
        });
    }

    // The region loses `delta` from its front.
    ops.extend(shrink_gap_region(
        ti,
        &track.segments,
        first,
        last,
        delta,
        true,
    ));
    Ok(Batch {
        ops,
        desc: format!("trim gap in to {}", stamp(project, &t)),
    })
}

/// `o` — trim the out-edge of whatever is under the playhead:
/// - clip: its tail is cut at the playhead and a gap of the trimmed
///   material takes its place (everything else stays put);
/// - gap: the next clip's head extends back into it (material
///   permitting); a trailing gap shortens to the playhead.
pub fn trim_out_on(project: &Project, track: usize, playhead: f64) -> Result<Batch, EditError> {
    match route_at(project, track, playhead, true)? {
        TrimRoute::Nothing => Err(nothing_at(project, playhead)),
        TrimRoute::Consume(index) => consume_segment(project, track, index, false),
        TrimRoute::Edge { index, edge } => trim_out_at_on(project, track, index, edge),
    }
}

/// The resolved form: `si` is known and `t` lies inside it.
pub(super) fn trim_out_at_on(
    project: &Project,
    ti: usize,
    si: usize,
    t: Seconds,
) -> Result<Batch, EditError> {
    let track = track_at(project, ti)?;

    if let Segment::Clip(c) = &track.segments[si] {
        let seg_start = track.start_of(si);
        let new_len = t - seg_start;
        if new_len <= Seconds::from_integer(0) || new_len >= c.duration() {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        // A blend on the right is part of this clip: the trim moves its left
        // edge instead of leaving a gap.
        if let Some(batch) = trim_beside_blend_on(project, ti, si, t, true, false)? {
            return Ok(batch);
        }
        let after = Clip {
            id: c.id,
            asset: c.asset,
            asset_in: c.asset_in,
            asset_out: c.asset_in + source_span(c, new_len),
            speed: c.speed,
            effects: c.effects.clone(),
        };
        at_least_a_frame(project, &after.duration())?;
        let trimmed = seg_start + c.duration() - t;
        let mut ops = vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Clip(c.clone()),
            after: Segment::Clip(after),
        }];
        // The trimmed tail becomes gap: grow the neighboring gap when
        // there is one instead of fragmenting the track.
        if si + 1 < track.segments.len()
            && let Segment::Gap(g) = &track.segments[si + 1]
        {
            ops.push(EditOp::Replace {
                track: ti,
                index: si + 1,
                before: Segment::Gap(g.clone()),
                after: Segment::Gap(Gap {
                    duration: g.duration + trimmed,
                }),
            });
            let desc = format!("trim out to {}", stamp(project, &t));
            return coalesce_gaps_in_batch(project, ti, Batch { ops, desc });
        }
        if let Some(g) = gap_piece(trimmed) {
            ops.push(EditOp::Insert {
                track: ti,
                index: si + 1,
                segment: g,
            });
        }
        return Ok(Batch {
            ops,
            desc: format!("trim out to {}", stamp(project, &t)),
        });
    }

    if let Segment::Text(text) = &track.segments[si] {
        let seg_start = track.start_of(si);
        let new_len = t - seg_start;
        if new_len <= Seconds::from_integer(0) || new_len >= text.duration {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        let mut after = text.clone();
        after.duration = new_len;
        at_least_a_frame(project, &after.duration)?;
        let trimmed = text.duration - new_len;
        let mut ops = vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Text(text.clone()),
            after: Segment::Text(after),
        }];
        if si + 1 < track.segments.len()
            && let Segment::Gap(g) = &track.segments[si + 1]
        {
            ops.push(EditOp::Replace {
                track: ti,
                index: si + 1,
                before: Segment::Gap(g.clone()),
                after: Segment::Gap(Gap {
                    duration: g.duration + trimmed,
                }),
            });
            let desc = format!("trim out to {}", stamp(project, &t));
            return coalesce_gaps_in_batch(project, ti, Batch { ops, desc });
        }
        if let Some(g) = gap_piece(trimmed) {
            ops.push(EditOp::Insert {
                track: ti,
                index: si + 1,
                segment: g,
            });
        }
        return Ok(Batch {
            ops,
            desc: format!("trim out to {}", stamp(project, &t)),
        });
    }

    // Gap region: the playhead trims the region's out-edge.
    let (ti, first, last, _rs, re) = gap_region_at(project, ti, &t)?;
    let delta = re - t;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let mut ops = Vec::new();

    // The next clip's head extends back into the region (if one exists). A
    // transition has no material to stretch in, so the region just shrinks.
    if last + 1 < track.segments.len()
        && let Segment::Clip(next) = &track.segments[last + 1]
    {
        let ni = last + 1;
        let next = next.clone();
        let mut after = next.clone();
        after.asset_in = next.asset_in - source_span(&next, delta);
        after.rebase_crop_keys(-delta);
        if after.asset_in < Seconds::from_integer(0) {
            return Err(EditError::BeforeAsset {
                id: next.id,
                needed: stamp(project, &source_span(&next, delta)),
                ain: stamp(project, &next.asset_in),
            });
        }
        ops.push(EditOp::Replace {
            track: ti,
            index: ni,
            before: Segment::Clip(next),
            after: Segment::Clip(after),
        });
    }

    // The region loses `delta` from its back.
    ops.extend(shrink_gap_region(
        ti,
        &track.segments,
        first,
        last,
        delta,
        false,
    ));
    Ok(Batch {
        ops,
        desc: format!("trim gap out to {}", stamp(project, &t)),
    })
}

/// The message for a route that lands on nothing to trim.
pub(super) fn nothing_at(project: &Project, at: f64) -> EditError {
    match exact_time(at) {
        Ok(t) => EditError::NothingToTrim(stamp(project, &t)),
        Err(error) => error,
    }
}
