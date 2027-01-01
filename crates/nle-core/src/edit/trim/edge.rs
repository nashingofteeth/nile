//! Clip-edge trims: `i`/`o`, including the gap-region arm.
//!
//! Targeting is resolved from the raw position (`target::route_at`), then the
//! edge inside that segment is snapped and clamped; see `target.rs`.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, MAX_TIMELINE_SECONDS, Segment};

use super::super::util::{
    at_least_a_frame, checked_source_edge, checked_time_add, checked_time_sub,
    coalesce_gaps_in_batch, exact_time, gap_piece, gap_region_at, stamp, track_at,
    video_track_index,
};
use super::super::{Batch, EditError, EditOp};
use super::blend::{trim_beside_blend_on, trim_blend_on};
use super::finish_trim;
use super::gap::{ripple_gap_in_at, ripple_gap_out_at, shrink_gap_region};
use super::target::{TrimRoute, consume_segment, consume_span, edge_span, route_at};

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
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, false)?;
            finish_trim(project, track, batch, removed)
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, false);
            let batch = trim_in_at_on(project, track, index, edge, false)?;
            finish_trim(project, track, batch, removed)
        }
    }
}

/// The resolved form: `si` is known and `t` lies inside it.
pub(crate) fn trim_in_at_on(
    project: &Project,
    ti: usize,
    si: usize,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    let track = track_at(project, ti)?;

    if let Segment::Clip(c) = &track.segments[si] {
        let seg_start = track.start_of(si);
        let delta = checked_time_sub(&t, &seg_start)?;
        if delta <= Seconds::from_integer(0) {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        // A blend on the left is part of this clip: the trim moves its right
        // edge instead of leaving a gap.
        if let Some(batch) = trim_beside_blend_on(project, ti, si, t, false, ripple)? {
            return Ok(batch);
        }
        let (asset_in, _) = checked_source_edge(c, delta, &c.asset_in, true)?;
        let mut after = Clip {
            asset_in,
            ..c.clone()
        };
        after.rebase_crop_keys(delta)?;
        let duration = after
            .checked_duration()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        at_least_a_frame(project, &duration)?;
        let desc = format!("trim in to {}", stamp(project, &t));
        let mut ops = vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Clip(c.clone()),
            after: Segment::Clip(after),
        }];
        if ripple {
            return Ok(Batch {
                ops,
                desc,
                ..Batch::default()
            });
        }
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
                    duration: checked_time_add(&g.duration, &delta)?,
                }),
            });
            return coalesce_gaps_in_batch(
                project,
                ti,
                Batch {
                    ops,
                    desc,
                    ..Batch::default()
                },
            );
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
            desc,
            ..Batch::default()
        });
    }

    if let Segment::Text(text) = &track.segments[si] {
        let delta = checked_time_sub(&t, &track.start_of(si))?;
        if delta <= Seconds::from_integer(0) {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        return trim_text_edge(
            project,
            track,
            ti,
            si,
            text,
            checked_time_sub(&text.duration, &delta)?,
            delta,
            true,
            t,
            ripple,
        );
    }

    if let Segment::Adjustment(adjustment) = &track.segments[si] {
        return trim_adjustment_in(project, track, ti, si, adjustment, t, ripple);
    }

    if let Segment::Sequence(nested) = &track.segments[si] {
        return trim_nested_in(project, track, ti, si, nested, t, ripple);
    }

    if matches!(track.segments[si], Segment::Transition(_)) {
        return trim_blend_on(project, ti, t, false)?
            .ok_or_else(|| EditError::NothingToTrim(stamp(project, &t)));
    }

    if ripple {
        return ripple_gap_in_at(project, ti, &t);
    }
    trim_gap_in_at_on(project, track, ti, t)
}

fn trim_gap_in_at_on(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    t: Seconds,
) -> Result<Batch, EditError> {
    // Gap region: [first..=last] are Gap segments; the playhead trims the
    // region's in-edge.
    let (ti, first, last, rs, _re) = gap_region_at(project, ti, &t)?;
    let delta = checked_time_sub(&t, &rs)?;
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
        let (asset_out, _) = checked_source_edge(&prev, delta, &prev.asset_out, true)?;
        after.asset_out = asset_out;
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
    ops.extend(shrink_gap_region(ti, &track.segments, first, last, delta)?);
    Ok(Batch {
        ops,
        desc: format!("trim gap in to {}", stamp(project, &t)),
        ..Batch::default()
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
        TrimRoute::Consume(index) => {
            let removed = consume_span(project, track, index);
            let batch = consume_segment(project, track, index, false)?;
            finish_trim(project, track, batch, removed)
        }
        TrimRoute::Edge { index, edge } => {
            let removed = edge_span(project, track, index, edge, true);
            let batch = trim_out_at_on(project, track, index, edge, false)?;
            finish_trim(project, track, batch, removed)
        }
    }
}

/// The resolved form: `si` is known and `t` lies inside it.
pub(crate) fn trim_out_at_on(
    project: &Project,
    ti: usize,
    si: usize,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    let track = track_at(project, ti)?;

    if let Segment::Clip(c) = &track.segments[si] {
        let seg_start = track.start_of(si);
        let new_len = checked_time_sub(&t, &seg_start)?;
        let clip_dur = c
            .checked_duration()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        if new_len <= Seconds::from_integer(0) || new_len >= clip_dur {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        // A blend on the right is part of this clip: the trim moves its left
        // edge instead of leaving a gap.
        if let Some(batch) = trim_beside_blend_on(project, ti, si, t, true, ripple)? {
            return Ok(batch);
        }
        let (asset_out, _) = checked_source_edge(c, new_len, &c.asset_in, true)?;
        let after = Clip {
            asset_out,
            ..c.clone()
        };
        let duration = after
            .checked_duration()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        at_least_a_frame(project, &duration)?;
        let trimmed = checked_time_sub(&clip_dur, &new_len)?;
        let desc = format!("trim out to {}", stamp(project, &t));
        let mut ops = vec![EditOp::Replace {
            track: ti,
            index: si,
            before: Segment::Clip(c.clone()),
            after: Segment::Clip(after),
        }];
        if ripple {
            return Ok(Batch {
                ops,
                desc,
                ..Batch::default()
            });
        }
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
                    duration: checked_time_add(&g.duration, &trimmed)?,
                }),
            });
            return coalesce_gaps_in_batch(
                project,
                ti,
                Batch {
                    ops,
                    desc,
                    ..Batch::default()
                },
            );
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
            desc,
            ..Batch::default()
        });
    }

    if let Segment::Text(text) = &track.segments[si] {
        let new_len = checked_time_sub(&t, &track.start_of(si))?;
        if new_len <= Seconds::from_integer(0) || new_len >= text.duration {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        let trimmed = checked_time_sub(&text.duration, &new_len)?;
        return trim_text_edge(
            project, track, ti, si, text, new_len, trimmed, false, t, ripple,
        );
    }

    if let Segment::Adjustment(adjustment) = &track.segments[si] {
        return trim_adjustment_out(project, track, ti, si, adjustment, t, ripple);
    }

    if let Segment::Sequence(nested) = &track.segments[si] {
        let dur = nested
            .checked_duration()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        let new_len = checked_time_sub(&t, &track.start_of(si))?;
        if new_len <= Seconds::from_integer(0) || new_len >= dur {
            return Err(EditError::NothingToTrim(stamp(project, &t)));
        }
        let trimmed = checked_time_sub(&dur, &new_len)?;
        return trim_nested_edge(
            project, track, ti, si, nested, new_len, trimmed, false, t, ripple,
        );
    }

    if matches!(track.segments[si], Segment::Transition(_)) {
        return trim_blend_on(project, ti, t, true)?
            .ok_or_else(|| EditError::NothingToTrim(stamp(project, &t)));
    }

    if ripple {
        return ripple_gap_out_at(project, ti, &t);
    }
    trim_gap_out_at_on(project, ti, track, t)
}

fn trim_gap_out_at_on(
    project: &Project,
    ti: usize,
    track: &crate::timeline::Track,
    t: Seconds,
) -> Result<Batch, EditError> {
    // Gap region: the playhead trims the region's out-edge.
    let (ti, first, last, _rs, re) = gap_region_at(project, ti, &t)?;
    let delta = checked_time_sub(&re, &t)?;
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
        let (asset_in, span) = checked_source_edge(&next, delta, &next.asset_in, false)?;
        after.asset_in = asset_in;
        after.rebase_crop_keys(-delta)?;
        if after.asset_in < Seconds::from_integer(0) {
            return Err(EditError::BeforeAsset {
                id: next.id,
                needed: stamp(project, &span),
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
    ops.extend(shrink_gap_region(ti, &track.segments, first, last, delta)?);
    Ok(Batch {
        ops,
        desc: format!("trim gap out to {}", stamp(project, &t)),
        ..Batch::default()
    })
}

/// Replace a text segment with one of `new_dur`. Unless `ripple` is set, leave
/// the `trimmed` span as a gap on the trimmed side (grow a neighbouring gap or
/// insert a piece), coalescing any gaps the edit joins. Shared by the in/out
/// text trims.
#[allow(clippy::too_many_arguments)]
fn trim_text_edge(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    text: &crate::timeline::TextSegment,
    new_dur: Seconds,
    trimmed: Seconds,
    head: bool,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    at_least_a_frame(project, &new_dur)?;
    let mut after = text.clone();
    after.duration = new_dur;
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Text(text.clone()),
        after: Segment::Text(after),
    }];
    let desc = if head {
        format!("trim in to {}", stamp(project, &t))
    } else {
        format!("trim out to {}", stamp(project, &t))
    };
    if ripple {
        return Ok(Batch {
            ops,
            desc,
            ..Batch::default()
        });
    }
    let gap_index = if head {
        si.checked_sub(1)
    } else {
        (si + 1 < track.segments.len()).then_some(si + 1)
    };
    let grew_gap =
        gap_index.is_some_and(|gi| matches!(track.segments.get(gi), Some(Segment::Gap(_))));
    if let Some(gi) = gap_index
        && let Segment::Gap(g) = &track.segments[gi]
    {
        ops.push(EditOp::Replace {
            track: ti,
            index: gi,
            before: Segment::Gap(g.clone()),
            after: Segment::Gap(Gap {
                duration: checked_time_add(&g.duration, &trimmed)?,
            }),
        });
    } else if let Some(g) = gap_piece(trimmed) {
        ops.push(EditOp::Insert {
            track: ti,
            index: if head { si } else { si + 1 },
            segment: g,
        });
    }
    if grew_gap {
        coalesce_gaps_in_batch(
            project,
            ti,
            Batch {
                ops,
                desc,
                ..Batch::default()
            },
        )
    } else {
        Ok(Batch {
            ops,
            desc,
            ..Batch::default()
        })
    }
}

/// Trim an adjustment layer's head to `t`, keeping key origins.
fn trim_adjustment_in(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    adjustment: &crate::timeline::AdjustmentSegment,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    let delta = checked_time_sub(&t, &track.start_of(si))?;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    trim_adjustment_edge(
        project,
        track,
        ti,
        si,
        adjustment,
        checked_time_sub(&adjustment.duration, &delta)?,
        delta,
        true,
        t,
        ripple,
    )
}

/// Trim a nested segment's head to `t` (the window in-point advances).
fn trim_nested_in(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    nested: &crate::timeline::NestedSequence,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    let dur = nested
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let delta = checked_time_sub(&t, &track.start_of(si))?;
    if delta <= Seconds::from_integer(0) {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    trim_nested_edge(
        project,
        track,
        ti,
        si,
        nested,
        checked_time_sub(&dur, &delta)?,
        delta,
        true,
        t,
        ripple,
    )
}

/// Replace a nested-sequence segment with one of `new_dur`, adjusting the
/// source window from the trimmed side. Unless `ripple` is set, leave the
/// trimmed span as a gap on the trimmed side.
#[allow(clippy::too_many_arguments)]
fn trim_nested_edge(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    nested: &crate::timeline::NestedSequence,
    new_dur: Seconds,
    trimmed: Seconds,
    head: bool,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    at_least_a_frame(project, &new_dur)?;
    let after = if head {
        nested.trimmed(trimmed, new_dur)?
    } else {
        nested.trimmed(Seconds::from_integer(0), new_dur)?
    };
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Sequence(nested.clone()),
        after: Segment::Sequence(after),
    }];
    let desc = if head {
        format!("trim in to {}", stamp(project, &t))
    } else {
        format!("trim out to {}", stamp(project, &t))
    };
    if ripple {
        return Ok(Batch {
            ops,
            desc,
            ..Batch::default()
        });
    }
    let gap_index = if head {
        si.checked_sub(1)
    } else {
        (si + 1 < track.segments.len()).then_some(si + 1)
    };
    let grew_gap =
        gap_index.is_some_and(|gi| matches!(track.segments.get(gi), Some(Segment::Gap(_))));
    if let Some(gi) = gap_index
        && let Segment::Gap(g) = &track.segments[gi]
    {
        ops.push(EditOp::Replace {
            track: ti,
            index: gi,
            before: Segment::Gap(g.clone()),
            after: Segment::Gap(Gap {
                duration: checked_time_add(&g.duration, &trimmed)?,
            }),
        });
    } else if let Some(g) = gap_piece(trimmed) {
        ops.push(EditOp::Insert {
            track: ti,
            index: if head { si } else { si + 1 },
            segment: g,
        });
    }
    if grew_gap {
        coalesce_gaps_in_batch(
            project,
            ti,
            Batch {
                ops,
                desc,
                ..Batch::default()
            },
        )
    } else {
        Ok(Batch {
            ops,
            desc,
            ..Batch::default()
        })
    }
}

/// Trim an adjustment layer's out-edge to `t`, keeping key origins.
#[allow(clippy::too_many_arguments)]
fn trim_adjustment_out(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    adjustment: &crate::timeline::AdjustmentSegment,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    let new_len = checked_time_sub(&t, &track.start_of(si))?;
    if new_len <= Seconds::from_integer(0) || new_len >= adjustment.duration {
        return Err(EditError::NothingToTrim(stamp(project, &t)));
    }
    let trimmed = checked_time_sub(&adjustment.duration, &new_len)?;
    trim_adjustment_edge(
        project, track, ti, si, adjustment, new_len, trimmed, false, t, ripple,
    )
}

/// Replace an adjustment segment with one of `new_dur`. Unless `ripple` is
/// set, leave the `trimmed` span as a gap on the trimmed side; a head trim
/// advances key origins so the surviving frames sample the same authored line.
#[allow(clippy::too_many_arguments)]
fn trim_adjustment_edge(
    project: &Project,
    track: &crate::timeline::Track,
    ti: usize,
    si: usize,
    adjustment: &crate::timeline::AdjustmentSegment,
    new_dur: Seconds,
    trimmed: Seconds,
    head: bool,
    t: Seconds,
    ripple: bool,
) -> Result<Batch, EditError> {
    at_least_a_frame(project, &new_dur)?;
    let mut after = adjustment.clone();
    after.duration = new_dur;
    if head {
        after.shift_key_origins(trimmed)?;
    }
    let mut ops = vec![EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Adjustment(adjustment.clone()),
        after: Segment::Adjustment(after),
    }];
    let desc = if head {
        format!("trim in to {}", stamp(project, &t))
    } else {
        format!("trim out to {}", stamp(project, &t))
    };
    if ripple {
        return Ok(Batch {
            ops,
            desc,
            ..Batch::default()
        });
    }
    let gap_index = if head {
        si.checked_sub(1)
    } else {
        (si + 1 < track.segments.len()).then_some(si + 1)
    };
    let grew_gap =
        gap_index.is_some_and(|gi| matches!(track.segments.get(gi), Some(Segment::Gap(_))));
    if let Some(gi) = gap_index
        && let Segment::Gap(g) = &track.segments[gi]
    {
        ops.push(EditOp::Replace {
            track: ti,
            index: gi,
            before: Segment::Gap(g.clone()),
            after: Segment::Gap(Gap {
                duration: checked_time_add(&g.duration, &trimmed)?,
            }),
        });
    } else if let Some(g) = gap_piece(trimmed) {
        ops.push(EditOp::Insert {
            track: ti,
            index: if head { si } else { si + 1 },
            segment: g,
        });
    }
    if grew_gap {
        coalesce_gaps_in_batch(
            project,
            ti,
            Batch {
                ops,
                desc,
                ..Batch::default()
            },
        )
    } else {
        Ok(Batch {
            ops,
            desc,
            ..Batch::default()
        })
    }
}

/// The message for a route that lands on nothing to trim.
pub(super) fn nothing_at(project: &Project, at: f64) -> EditError {
    match exact_time(at) {
        Ok(t) => EditError::NothingToTrim(stamp(project, &t)),
        Err(error) => error,
    }
}
